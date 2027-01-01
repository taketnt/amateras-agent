//! Dry-run migration planning. Input is an owner-provided inventory snapshot.
//! A plan is descriptive and never authorizes execution.
use super::{
    gateway_migrate_backends_browser as browser, gateway_migrate_backends_host as host_tools,
    gateway_migrate_backends_windows as windows,
};
use crate::gateway::webapp_listener::{configured_address, loopback_companion};
use serde_json::{json, Value};

pub type BackendPlan = Value;
pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_BLOCKED: i32 = 3;
pub const EXIT_UNSUPPORTED: i32 = 6;
pub const APPLY_STEPS: &[&str] = &[
    "preflight",
    "manifest",
    "webapp_bundle",
    "write_config",
    "gateway_service",
    "stop_old_backend",
    "start_gateway",
    "verify",
];

pub fn probe_host(bind: &str) -> &str {
    match bind {
        "" | "localhost" | "0.0.0.0" => "127.0.0.1",
        "::" => "::1",
        _ => bind,
    }
}

pub fn format_address(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub fn parse_address(text: &str) -> Option<(String, u16)> {
    let (raw, number) = text.trim().rsplit_once(':')?;
    let host = if let Some(tail) = raw.strip_prefix('[') {
        tail.strip_suffix(']')?
    } else {
        raw
    };
    if host.is_empty() || host.contains(['[', ']']) || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = number.parse().ok()?;
    (port > 0).then(|| (host.to_owned(), port))
}

pub fn provider_names(raw: &Value) -> Vec<String> {
    let mut names: Vec<_> = raw
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            p.as_str()
                .or_else(|| p["name"].as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .collect();
    names.sort();
    names
}

pub fn idle_gateway(stray: &Value) -> bool {
    stray["idle_exit"] == true && stray["chats"] == 0
}

pub fn relay_gateway_of(rec: &Value, stray: &Value) -> bool {
    rec["pid"].as_u64().is_some_and(|pid| pid > 0)
        && stray["idle_exit"] == true
        && stray["parent"] == rec["pid"]
        && rec["start_time"]
            .as_f64()
            .zip(stray["start_time"].as_f64())
            .is_none_or(|(born, started)| started >= born)
}

fn note(plan: &mut Value, category: &str, text: &str) {
    plan[category]
        .as_array_mut()
        .unwrap()
        .push(Value::from(text));
}

fn select(item: &Value, home: &str) -> bool {
    let kind = item["supervisor"].as_str().unwrap_or("");
    if matches!(kind, "desktop-ssh" | "desktop-local") || item["this_home"] == false {
        return false;
    }
    if item["home"]
        .as_str()
        .map_or(item["this_home"] != true, |s| s != home)
    {
        return false;
    }
    item["running"] != false
        || !matches!(kind, "systemd" | "nix-systemd")
        || matches!(
            item["state"].as_str(),
            None | Some("enabled" | "enabled-runtime" | "linked" | "linked-runtime")
        )
}

fn runtime(item: &Value) -> Option<(String, String, u16)> {
    if let Some(words) = item["argv"].as_array().filter(|a| !a.is_empty()) {
        let args = words
            .iter()
            .map(|s| s.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        return host_tools::backend_runtime(&args);
    }
    let mode = item["mode"].as_str()?;
    if !matches!(mode, "serve" | "dashboard") {
        return None;
    }
    Some((
        mode.into(),
        item["host"].as_str()?.into(),
        crate::gateway::webapp_listener::configured_port(&item["port"])?,
    ))
}

pub fn build_plan(host: &Value, force_interrupt: bool) -> BackendPlan {
    let home = host["home"].as_str().unwrap_or("");
    let mut plan = json!({
        "home":home, "old_backend":null, "old_address":null, "new_address":null, "dial":null,
        "keep_webapp_address":false, "copy_env_keys":[], "generate_secret":false, "public_url":null,
        "gateway":{}, "linger":host["linger"].as_bool(), "running_turns":null,
        "blockers":[], "forceable_blockers":[], "takes_over":[], "unsupported":[], "notices":[],
        "steps":[], "nothing_to_do":false, "config_writes":{}
    });
    if home.is_empty()
        || !host["items"].is_array()
        || host["config_problem"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        note(
            &mut plan,
            "blockers",
            "Incomplete home, inventory or configuration.",
        );
        return plan;
    }
    if host["hidden_listener"] == true || host["inventory_complete"] == false {
        note(&mut plan, "blockers", "Listener inventory incomplete.");
    }
    let mut candidates = Vec::new();
    for item in host["items"].as_array().unwrap() {
        if select(item, home) {
            candidates.push(item);
        } else if item["running"] == true
            && item["home"].is_null()
            && item["this_home"].is_null()
            && !matches!(
                item["supervisor"].as_str(),
                Some("desktop-ssh" | "desktop-local")
            )
        {
            note(
                &mut plan,
                "blockers",
                "Active backend has unverifiable ownership.",
            );
        }
    }
    if candidates.len() > 1 {
        note(
            &mut plan,
            "blockers",
            "Multiple backends could own this profile.",
        );
        return plan;
    }
    let Some(&item) = candidates.first() else {
        let idle = plan["blockers"].as_array().unwrap().is_empty();
        plan["nothing_to_do"] = json!(idle);
        return plan;
    };
    if host["runs_elsewhere"] == true
        || matches!(host["gateway_owner"].as_str(), Some("other" | "unknown"))
        || host["inside_backend"] == true
        || host["managed"] == true
    {
        note(
            &mut plan,
            "blockers",
            "Migration requires the local owner outside the managed service.",
        );
    }
    let kind = item["supervisor"].as_str().unwrap_or("");
    let supported = if host["os_family"] == "win32" {
        windows::drive_kind(item, host).is_ok()
    } else {
        match kind {
            "manual" => true,
            "systemd" | "launchd" => {
                item["scope"] == "user" && item["unit"].as_str().is_some_and(|s| !s.is_empty())
            }
            _ => false,
        }
    };
    if !supported {
        plan["unsupported"] = json!([{"supervisor":kind,"unit":item["unit"],"pid":item["pid"],
            "instructions":"Manual owner review required.","steps":[]}]);
        return plan;
    }
    let Some((mode, bind, port)) = runtime(item) else {
        note(
            &mut plan,
            "blockers",
            "Missing or ambiguous backend address.",
        );
        return plan;
    };
    let Ok(addr) = configured_address(&json!({"host":bind, "port":port})) else {
        note(
            &mut plan,
            "blockers",
            "Cannot retain the original listener address.",
        );
        return plan;
    };
    let ip = addr.ip().to_string();
    let dial = probe_host(&ip);
    let mut verify = vec![dial.to_string()];
    if let Some(other) = loopback_companion(addr.ip()) {
        verify.push(other.to_string());
    }
    let active = item["running"].as_bool().unwrap_or(true);
    if active
        && (item["pid"].as_u64().unwrap_or(0) == 0
            || item["start_time"].as_f64().unwrap_or(0.0) <= 0.0)
    {
        note(
            &mut plan,
            "blockers",
            "Missing process identity or start time.",
        );
    }
    plan["old_backend"] = json!({
        "supervisor":kind,"report_supervisor":kind,"mode":mode,"unit":item["unit"],"scope":item["scope"],
        "unit_path":item["unit_path"],"pid":item["pid"],"start_time":item["start_time"],
        "unit_file_state":item["state"],"was_active":active,"argv":[]
    });
    for key in [
        "kind",
        "unit",
        "scope",
        "installed",
        "enabled",
        "active",
        "pid",
        "start_time",
    ] {
        if let Some(v) = host["gateway"]
            .get(key)
            .filter(|v| !v.is_array() && !v.is_object())
        {
            plan["gateway"][key] = v.clone();
        }
    }
    plan["new_host"] = json!(ip);
    plan["new_port"] = json!(port);
    plan["old_host"] = json!(bind);
    plan["old_port"] = json!(port);
    plan["old_address"] = json!(format_address(&bind, port));
    plan["new_address"] = json!(format_address(&ip, port));
    plan["dial"] =
        json!({"host":dial,"old_host":dial,"old_port":port,"new_port":port,"verify_hosts":verify});
    if host["public_url"].as_str().is_some_and(|s| !s.is_empty()) {
        note(
            &mut plan,
            "blockers",
            "Public browser origins require independent review.",
        );
    }
    if let Err(reason) = browser::plan_sign_in(&plan, host) {
        note(&mut plan, "blockers", reason);
    }
    if mode != "serve" {
        note(
            &mut plan,
            "blockers",
            "Dashboard migration requires a separately provisioned Web application.",
        );
    }
    let turns = if active {
        item["running_turns"].as_u64()
    } else {
        Some(0)
    };
    plan["running_turns"] = json!(turns);
    if turns != Some(0)
        || (host["gateway"]["active"] == true && host["gateway"]["running_turns"] != 0)
    {
        let msg = "Running or unknown turn activity may be interrupted.";
        if force_interrupt {
            note(&mut plan, "notices", msg);
        } else {
            note(&mut plan, "blockers", msg);
            note(&mut plan, "forceable_blockers", msg);
        }
    }
    if exit_code(&plan) == EXIT_OK {
        plan["config_writes"] = json!({"webapp.enabled":true, "webapp.host":ip,"webapp.port":port});
        plan["steps"] = Value::Array(
            APPLY_STEPS
                .iter()
                .map(|&name| {
                    json!({"name":name,
            "title":if name == "webapp_bundle" { "skip bundle for headless serve" } else { name }})
                })
                .collect(),
        );
    }
    plan
}

pub fn exit_code(plan: &Value) -> i32 {
    if plan["blockers"].as_array().is_none_or(|v| !v.is_empty()) {
        EXIT_BLOCKED
    } else if plan["unsupported"].as_array().is_none_or(|v| !v.is_empty()) {
        EXIT_UNSUPPORTED
    } else {
        EXIT_OK
    }
}

pub fn format_plan(plan: &Value, dry_run: bool) -> Vec<String> {
    let mut lines = vec![if dry_run {
        "Backend migration dry run"
    } else {
        "Backend migration"
    }
    .to_owned()];
    if plan["nothing_to_do"] == true {
        lines.push("No matching backend.".into());
    }
    for category in ["blockers", "unsupported", "notices", "steps"] {
        for entry in plan[category].as_array().into_iter().flatten() {
            if let Some(line) = entry
                .as_str()
                .or_else(|| entry["instructions"].as_str())
                .or_else(|| entry["title"].as_str())
            {
                lines.push(line.to_string());
            }
        }
    }
    lines
}

crate::hermes_cli::config::readers! {
    Cfg {
        dashboard_basic_auth ["dashboard", "basic_auth"],
        dashboard,
        webapp,
        secrets,
    }
}

pub fn prefix_env_signals(value: &str) -> bool {
    ["--block-signal", "--default-signal", "--ignore-signal"]
        .iter()
        .any(|part| value.starts_with(part))
}

pub fn prefix_system_launchd_dirs(value: &str) -> bool {
    ["/Library/LaunchDaemons/", "/System/Library/LaunchDaemons/"]
        .iter()
        .any(|part| value.starts_with(part))
}

pub fn matches_env_inert(value: &str) -> bool {
    matches!(
        value,
        "-0" | "--null" | "-v" | "--debug" | "--list-signal-handling"
    )
}

crate::native::patterns::compiled!(ENV_ASSIGNMENT_PATTERN, r#"(?s)^[A-Za-z_][A-Za-z0-9_]*="#);

crate::native::patterns::compiled!(
    PYTHON_EXE_PATTERN,
    r#"(?i)^pythonw?(\d+(\.\d+)*)?(\.exe)?$"#
);

crate::native::patterns::compiled!(SHORT_C_CLUSTER_PATTERN, r#"^-[A-Za-z]+c$"#);

crate::native::patterns::compiled!(PAIR_PATTERN, r#"\A(?:[A-Za-z_][A-Za-z0-9_]*=)"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Status {
        health,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Props {
        active_state ["ActiveState"],
        control_group ["ControlGroup"] || null,
        unit_file_state ["UnitFileState"],
    }
    Rec {
        mode,
        pid,
        was_active,
    }
}

crate::native::inputs::required! {
    Gs {
        active,
        enabled,
        foreign,
        installed,
        kind,
        running_pid,
        system_unit,
    }
    Rec {
        pid,
        scope,
        unit,
    }
    Stray {
        chats,
        idle_exit,
    }
    Unit {
        path,
        system,
        unit,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entered {
        stop_old_backend ["stop_old_backend"],
    }
    Memo {
        windows_drive ["_windows_drive"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Gs {
        unit_or_kind ["unit", "kind"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        webapp,
    }
    Dashboard {
        public_url,
    }
    Gateway {
        kind,
    }
    Gs {
        active,
        enabled,
        foreign,
        installed,
        kind,
        state_unread,
        system_unit,
        task,
        unit,
    }
    Rec {
        supervisor,
    }
    Stray {
        chats,
        idle_exit,
        kinds || [],
        parent,
        start_time,
        system_unit,
        unit,
    }
    Webapp {
        public_url,
    }
}

crate::native::inputs::assign! {
    Memo {
        set_windows_drive ["_windows_drive"],
    }
    Rec {
        set_control_group ["control_group"],
        set_unit_file_state ["unit_file_state"],
        set_was_active ["was_active"],
        set_was_loaded ["was_loaded"] => true,
    }
}

crate::native::inputs::checks! {
    Gs {
        has_enabled ["enabled"] truthy,
        has_installed ["installed"] truthy,
        has_system_unit ["system_unit"] truthy,
        kind_is_launchd ["kind"] eq => "launchd",
        kind_is_windows ["kind"] eq => "windows",
    }
    Props {
        active_state_is_active ["ActiveState"] eq => "active",
    }
    Rec {
        has_scope ["scope"] truthy,
        has_unit ["unit"] truthy,
        mode_is_serve ["mode"] eq => "serve",
        supervisor_is_launchd ["supervisor"] eq => "launchd",
        supervisor_is_manual ["supervisor"] eq => "manual",
        supervisor_is_systemd ["supervisor"] eq => "systemd",
    }
    Status {
        health_is_missing ["health"] eq => "missing",
    }
}

crate::native::inputs::normalized! {
    Rec {
        scope_strip ["scope"] trim false true => "",
        unit_path_strip ["unit_path"] trim false true => "",
        unit_strip ["unit"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_and_activity() {
        assert_eq!(parse_address("[::1]:9119"), Some(("::1".into(), 9119)));
        assert!(parse_address("localhost:0").is_none());
        let mut facts = json!({"home":"/local","items":[{"home":"/local","mode":"serve","host":"::",
            "port":9119,"supervisor":"manual","pid":1,"start_time":12,"running_turns":2}]});
        assert_eq!(exit_code(&build_plan(&facts, true)), EXIT_BLOCKED);
        facts["auth_verified"] = json!(true);
        assert_eq!(exit_code(&build_plan(&facts, false)), EXIT_BLOCKED);
        assert_eq!(build_plan(&facts, true)["dial"]["host"], "::1");
        assert_eq!(exit_code(&build_plan(&facts, true)), EXIT_OK);
    }
    #[test]
    fn desktop_is_untouched() {
        let p = build_plan(
            &json!({"home":"/profile","items":[{"supervisor":"desktop-ssh","running":true}]}),
            false,
        );
        assert_eq!(p["nothing_to_do"], true);
    }
}
