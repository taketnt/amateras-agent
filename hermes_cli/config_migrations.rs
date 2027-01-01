//! Preview local migration steps on a copy. Version publication belongs to the
//! caller and is withheld when an omitted step requires review.
use super::{
    config_migrations_browser::{migrate_to_52, BrowserInputs},
    config_version_stamp::read_config_version_stamp,
};
use crate::tools::mcp::models::parse_boolish;
use serde_json::{json, Value};

pub const SUPPORT_FLOOR_VERSION: u64 = 12;
pub const LATEST_VERSION: u64 = 63;
const LEGACY: &[u64] = &[
    12, 14, 16, 17, 29, 33, 38, 39, 42, 43, 46, 50, 51, 52, 56, 58, 60,
];

#[derive(Default)]
pub struct MigrationInputs {
    pub browser: BrowserInputs,
    pub raw_config_text: String,
}

pub struct ConfigMigrationPlan {
    pub document: Value,
    pub doc_changed: bool,
    pub needs_write: bool,
    pub changes: Vec<u64>,
    pub review: Vec<u64>,
    pub stamp_to: Option<u64>,
    pub warnings: Vec<&'static str>,
}

pub fn compute_migration_stamp(
    current: Option<u64>,
    latest: u64,
    failed: Option<u64>,
) -> Option<u64> {
    match failed {
        None => Some(latest),
        Some(v) => current.map(|c| c.max(v.saturating_sub(1))),
    }
}

fn seeded_ttl(raw: &str) -> bool {
    let mut inside = false;
    let mut indent = None;
    for line in raw.lines() {
        let t = line.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t == line {
            inside = t.split('#').next().unwrap_or("").trim() == "prompt_caching:";
            indent = None;
            continue;
        }
        let n = line.len() - t.len();
        if inside && *indent.get_or_insert(n) == n {
            if let Some((ttl, note)) = t.strip_prefix("cache_ttl:").and_then(|s| s.split_once('#'))
            {
                return matches!(ttl.trim(), "5m" | "'5m'" | "\"5m\"")
                    && note.trim() == "use \"1h\" for long sessions with pauses between turns";
            }
        }
    }
    false
}

fn remove(value: &mut Value, key: &str) -> Option<Value> {
    value.as_object_mut()?.remove(key)
}

fn number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}

pub fn pending_lsp_defaults(doc: &Value) -> Value {
    let mut patch = json!({});
    if doc["lsp"]["enabled"] == true {
        patch["enabled"] = json!(false);
    }
    if doc["lsp"]["install_strategy"] == "auto" {
        patch["install_strategy"] = json!("manual");
    }
    patch
}

fn migrate_summary(doc: &mut Value) -> bool {
    for field in ["model", "provider", "base_url"] {
        let key = format!("summary_{field}");
        let Some(comp) = doc.get_mut("compression") else {
            break;
        };
        let Some(raw) = remove(comp, &key) else {
            continue;
        };
        if raw.is_null() {
            continue;
        }
        let Some(value) = raw.as_str().map(str::trim) else {
            return false;
        };
        if value.is_empty() || field == "provider" && value == "auto" {
            continue;
        }
        for path in ["/auxiliary", "/auxiliary/compression"] {
            if doc
                .pointer(path)
                .is_some_and(|v| !v.is_null() && !v.is_object())
            {
                return false;
            }
        }
        let current = &doc["auxiliary"]["compression"][field];
        if current.is_null() || current == "" || field == "provider" && current == "auto" {
            doc["auxiliary"]["compression"][field] = json!(value);
        }
    }
    true
}

fn migrate_advisors(preset: &mut Value) {
    let Some(raw) = preset.get_mut("reference_models") else {
        return;
    };
    let decoded = match raw.as_str() {
        Some(text) => match serde_json::from_str::<Value>(text) {
            Ok(v) => v,
            Err(_) => return,
        },
        None => raw.clone(),
    };
    let mut slots = match decoded {
        Value::Array(list) => list,
        Value::Object(_) => vec![decoded],
        _ => return,
    };
    let mut changed = false;
    for slot in &mut slots {
        let retired = super::model_retirement::model_retirement(
            slot["provider"].as_str().unwrap_or_default(),
            slot["model"].as_str().unwrap_or_default(),
        );
        if retired.is_some_and(|m| m.model == "gpt-5.5") {
            slot["model"] = json!("gpt-6.1-sol");
            changed = true;
        }
    }
    if changed {
        *raw = Value::Array(slots)
    }
}

fn apply_step(v: u64, doc: &mut Value, inputs: &MigrationInputs) -> Result<bool, String> {
    for (version, path, old, new) in [
        (25, "/model_catalog/ttl_hours", 24, 1),
        (36, "/delegation/max_iterations", 50, 250),
        (37, "/delegation/max_concurrent_children", 3, 10),
        (44, "/curator/stale_after_days", 30, 14),
        (44, "/curator/archive_after_days", 90, 30),
        (53, "/agent/clarify_timeout", 3600, 90),
        (63, "/paste_collapse_threshold", 5, 50),
        (63, "/paste_collapse_threshold_fallback", 5, 50),
        (63, "/paste_collapse_char_threshold", 2000, 10000),
    ] {
        if v == version {
            if let Some(value) = doc.pointer_mut(path).filter(|x| x.as_i64() == Some(old)) {
                *value = json!(new);
            }
        }
    }
    match v {
        12 if doc
            .get("custom_providers")
            .is_some_and(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty)) =>
        {
            return Ok(false)
        }
        14 if doc["stt"].get("model").is_some() => {
            let model = doc["stt"]["model"].clone();
            let target = match doc["stt"]["provider"].as_str().unwrap_or("local") {
                "local" | "local_command" => "local",
                "openai" => "openai",
                _ => return Ok(false),
            };
            if target == "local"
                && !matches!(
                    model.as_str(),
                    Some(
                        "tiny.en"
                            | "tiny"
                            | "base.en"
                            | "base"
                            | "small.en"
                            | "small"
                            | "medium.en"
                            | "medium"
                            | "large-v1"
                            | "large-v2"
                            | "large-v3"
                            | "large"
                            | "distil-large-v2"
                            | "distil-medium.en"
                            | "distil-small.en"
                            | "distil-large-v3"
                            | "distil-large-v3.5"
                            | "large-v3-turbo"
                            | "turbo"
                    )
                )
            {
                return Ok(false);
            }
            if doc["stt"][target].is_null() {
                doc["stt"][target] = json!({});
            }
            let data = doc["stt"][target]
                .as_object_mut()
                .ok_or("invalid STT settings")?;
            data.entry("model").or_insert(model);
            remove(&mut doc["stt"], "model");
        }
        16 => {
            let overrides = doc["display"]["tool_progress_overrides"].clone();
            for (name, mode) in overrides.as_object().into_iter().flatten() {
                if !matches!(
                    name.as_str(),
                    "slack"
                        | "a2a"
                        | "teams"
                        | "msteams"
                        | "google_chat"
                        | "googlechat"
                        | "line"
                        | "cli"
                        | "api_server"
                ) {
                    continue;
                }
                let display = &mut doc["display"];
                if display["platforms"].is_null() {
                    display["platforms"] = json!({});
                }
                if !display["platforms"].is_object() {
                    return Err("invalid display platforms".into());
                }
                if display["platforms"][name].is_null() {
                    display["platforms"][name] = json!({});
                }
                display["platforms"][name]
                    .as_object_mut()
                    .ok_or("invalid platform")?
                    .entry("tool_progress")
                    .or_insert_with(|| mode.clone());
            }
        }
        17 => return Ok(migrate_summary(doc)),
        21 | 23 => return Ok(false),
        29 => {
            for section in ["memory", "skills"] {
                if let Some(data) = doc.get_mut(section) {
                    if let Some(old) = remove(data, "write_mode") {
                        let Some(mode) = old.as_str() else {
                            return Ok(false);
                        };
                        if data["write_approval"] != true {
                            data["write_approval"] =
                                json!(mode.trim().eq_ignore_ascii_case("approve"));
                        }
                    }
                }
            }
        }
        31 | 32 => {
            if doc["agent"].is_null() {
                doc["agent"] = json!({});
            }
            if !doc["agent"].is_object() {
                return Err("invalid agent section".into());
            }
            let setting = &doc["agent"]["verify_on_stop"];
            if v == 31
                && (setting.is_null()
                    || setting
                        .as_str()
                        .is_some_and(|s| s.trim().eq_ignore_ascii_case("auto")))
                || v == 32 && setting == true
            {
                doc["agent"]["verify_on_stop"] = json!(false);
            }
        }
        33 => {
            if let Some(delegation) = doc.get_mut("delegation") {
                if let Some(old) = remove(delegation, "max_async_children")
                    .as_ref()
                    .and_then(number)
                {
                    if old
                        > number(&delegation["max_concurrent_children"])
                            .unwrap_or(3)
                            .max(3)
                    {
                        delegation["max_concurrent_children"] = json!(old);
                    }
                }
            }
        }
        34 if doc["display"].get("personality").is_some()
            || doc["agent"].get("system_prompt").is_some() =>
        {
            return Ok(false)
        }
        35 if doc["display"]["background_process_notifications"]
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("all")) =>
        {
            doc["display"]["background_process_notifications"] = json!("concise");
        }
        38 => {
            if let Some(enabled) = doc
                .pointer_mut("/plugins/enabled")
                .and_then(Value::as_array_mut)
            {
                enabled.retain(|v| {
                    !matches!(v.as_str(), Some("nemo_relay" | "observability/nemo_relay"))
                });
            }
        }
        39 => {
            for section in ["platform_toolsets", "known_builtin_toolsets"] {
                if let Some(map) = doc.get_mut(section).and_then(Value::as_object_mut) {
                    for list in map.values_mut().filter_map(Value::as_array_mut) {
                        list.retain(|s| s != "bfl");
                    }
                }
            }
        }
        40 if doc["model_catalog"]["ttl_hours"] == 1
            && doc["model_catalog"].get("ttl_minutes").is_none() =>
        {
            remove(&mut doc["model_catalog"], "ttl_hours");
        }
        42 => {
            if let Some(cron) = doc.get_mut("cron") {
                remove(cron, "model_drift_guard");
            }
        }
        43 if doc["gateway"].get("multiplex_profile_allowlist").is_some() => return Ok(false),
        45 => {
            let disabled = &doc["agent"]["disabled_toolsets"];
            let opted_out = disabled
                .as_str()
                .is_some_and(|s| s.split(',').any(|k| k.trim() == "connections"))
                || disabled
                    .as_array()
                    .is_some_and(|list| list.iter().any(|k| k == "connections"));
            if !opted_out {
                for (platform, tools) in doc["platform_toolsets"].as_object().into_iter().flatten()
                {
                    if tools.as_array().is_some_and(|items| {
                        !items.is_empty() && !items.iter().any(|s| s == "connections")
                    }) && !doc["known_builtin_toolsets"][platform]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|s| s == "connections"))
                    {
                        // Enabling a previously unoffered toolset requires an explicit decision.
                        return Ok(false);
                    }
                }
            }
        }
        46 => {
            if let Some(servers) = doc.get_mut("mcp_servers").and_then(Value::as_object_mut) {
                for server in servers.values_mut() {
                    if parse_boolish(&server["disabled"], false) {
                        remove(server, "disabled");
                        server["enabled"] = json!(false);
                    }
                }
            }
        }
        47 if doc["compression"]["threshold_tokens"] == 256000 => {
            remove(&mut doc["compression"], "threshold_tokens");
        }
        48 if matches!(
            doc["terminal"]["docker_image"].as_str(),
            Some(
                "nikolaik/python-nodejs:python3.11-nodejs20"
                    | "nikolaik/python-nodejs:python3.14-nodejs22"
            )
        ) =>
        {
            remove(&mut doc["terminal"], "docker_image");
        }
        50 => {
            if let Some(security) = doc.get_mut("security") {
                for key in [
                    "tirith_enabled",
                    "tirith_path",
                    "tirith_timeout",
                    "tirith_fail_open",
                ] {
                    remove(security, key);
                }
            }
        }
        51 => {
            if let Some(cron) = doc.get_mut("cron") {
                remove(cron, "bot_chat_delivery_timeout_seconds");
            }
        }
        52 => {
            let moved = migrate_to_52(doc, &inputs.browser)?;
            if moved.was_disabled {
                return Ok(false);
            }
        }
        54 if doc["prompt_caching"]["cache_ttl"] == "5m" && seeded_ttl(&inputs.raw_config_text) => {
            remove(&mut doc["prompt_caching"], "cache_ttl");
        }
        56 => {
            if let Some(moa) = doc.get_mut("moa") {
                migrate_advisors(moa);
                for preset in moa
                    .get_mut("presets")
                    .and_then(Value::as_object_mut)
                    .into_iter()
                    .flatten()
                    .map(|(_, v)| v)
                {
                    migrate_advisors(preset)
                }
            }
        }
        57 if doc["delegation"]["max_iterations"] == 250 => {
            remove(&mut doc["delegation"], "max_iterations");
        }
        58 => {
            if doc["voice"].is_null() {
                doc["voice"] = json!({});
            }
            if !doc["voice"].is_object() {
                return Err("invalid voice section".into());
            }
            if doc["voice"]["voice_chat_mode"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                doc["voice"]["voice_chat_mode"] = json!("chained");
            }
        }
        59 | 61 => {
            let old = if v == 59 {
                "gpt-live-1"
            } else {
                "gpt-live-1.1"
            };
            if doc["voice"]["gpt_live"]["model"] == old {
                remove(&mut doc["voice"]["gpt_live"], "model");
            }
        }
        62 if doc["tts"]["gemini"]["model"] == "gemini-2.5-flash-preview-tts" => {
            remove(&mut doc["tts"]["gemini"], "model");
        }
        60 => {
            let changes = pending_lsp_defaults(doc);
            for (name, value) in changes.as_object().into_iter().flatten() {
                doc["lsp"][name] = value.clone();
            }
        }
        _ => (),
    }
    Ok(true)
}

pub fn plan_migrations(
    raw: &Value,
    target: u64,
    inputs: &MigrationInputs,
) -> Result<ConfigMigrationPlan, String> {
    if !raw.is_object() || !(SUPPORT_FLOOR_VERSION..=LATEST_VERSION).contains(&target) {
        return Err("unsupported migration input".into());
    }
    if raw.get("_config_version").is_some_and(|v| v.is_f64()) {
        return Err("expected integer configuration version".into());
    }
    let (stamp, _) = read_config_version_stamp(Ok(Some(raw)), target, true)?;
    if stamp.is_some_and(|v| v < SUPPORT_FLOOR_VERSION || v > target) {
        return Err("unsupported configuration version".into());
    }
    let mut document = raw.clone();
    let mut changes = vec![];
    let mut review = vec![];
    for v in SUPPORT_FLOOR_VERSION..=target {
        if stamp.is_none() && !LEGACY.contains(&v)
            || stamp.is_some_and(|version| v <= version) && !matches!(v, 46 | 50)
        {
            continue;
        }
        let mut candidate = document.clone();
        if !apply_step(v, &mut candidate, inputs)? {
            review.push(v);
        } else if candidate != document {
            changes.push(v);
            document = candidate;
        }
    }
    let doc_changed = document != *raw;
    let mut warnings = Vec::new();
    if !review.is_empty() {
        warnings.push("manual migration review required before writing the configuration");
    }
    let stamp_to = review.is_empty().then_some(target);
    Ok(ConfigMigrationPlan {
        document,
        doc_changed,
        needs_write: review.is_empty() && (doc_changed || stamp != stamp_to),
        changes,
        review,
        stamp_to,
        warnings,
    })
}

pub fn migration_due_for_doc(raw: &Value, latest: u64) -> Result<bool, String> {
    let plan = plan_migrations(raw, latest, &MigrationInputs::default())?;
    Ok(plan.needs_write || !plan.review.is_empty())
}

crate::hermes_cli::config::readers! {
    Config {
        custom_providers,
        compression => {},
        auxiliary,
        delegation,
        display,
        agent,
        plugins,
        platform_toolsets,
        mcp_servers,
        security,
        prompt_caching,
    }
    PluginsCfg {
        disabled => [],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct PrintNotice {
        message: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ClearEnv {
        names: Vec<String>,
        notice_template: String,
        quiet: bool => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct StripSoulProtocol {
        quiet: bool => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct RemoveEnvIfEquals {
        name: String,
        value: String,
        notice: String,
        quiet: bool => false,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        api => "",
        base_url => "",
        name => "",
        url => "",
    }
    Results {
        failed_step,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        tool_progress_overrides,
    }
    Manifest {
        name,
    }
    Raw {
        verify_on_stop,
    }
    Section {
        cache_ttl,
    }
    Slot {
        model || "",
        provider || "",
    }
}

crate::native::inputs::required! {
    Config {
        stt,
    }
    RawStt {
        model,
    }
    Results {
        config_added,
        failed_step,
        warnings,
    }
    Sub {
        write_approval,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Existing {
        model ["model"],
    }
    Moa {
        reference_models ["reference_models"],
    }
    Offered {
        connections ["connections"],
    }
    PluginsCfg {
        enabled ["enabled"],
    }
    Raw {
        bot_chat_delivery_timeout_seconds ["bot_chat_delivery_timeout_seconds"],
        multiplex_profile_allowlist ["multiplex_profile_allowlist"],
        ttl_minutes ["ttl_minutes"],
    }
    RawDeleg {
        max_async_children ["max_async_children"],
    }
    Results {
        failed_step ["failed_step"],
    }
    Sub {
        write_mode ["write_mode"],
    }
    Target {
        tool_progress ["tool_progress"],
    }
    Toolsets {
        bfl ["bfl"],
        connections ["connections"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Aux {
        compression,
    }
    Config {
        agent,
        auxiliary,
        compression => {},
        custom_providers,
        delegation,
        display,
        mcp_servers,
        platform_toolsets,
        plugins,
        prompt_caching,
        security,
    }
    Gemini {
        model,
    }
    Live {
        model,
    }
    Plugins {
        enabled,
    }
    PluginsCfg {
        disabled => [],
    }
    Preset {
        reference_models,
    }
    RawAgent {
        system_prompt => "",
    }
    RawDeleg {
        max_concurrent_children => 3,
    }
    RawDisplay {
        personality => "",
    }
    RawStt {
        provider => "local",
    }
}

crate::native::inputs::edits! {
    Config {
        pop_custom_providers remove ["custom_providers"] => null,
    }
    NewEntry {
        pop_name remove ["name"] => null,
    }
    RawDeleg {
        pop_max_async_children remove ["max_async_children"],
    }
    Results {
        setdefault_config_added insert ["config_added"] => [],
        setdefault_warnings insert ["warnings"] => [],
    }
    Stt {
        pop_model remove ["model"] => null,
    }
    Sub {
        pop_write_mode remove ["write_mode"],
    }
}

crate::native::inputs::assign! {
    Config {
        set_agent ["agent"],
        set_auxiliary ["auxiliary"],
        set_compression ["compression"],
        set_config_version ["_config_version"],
        set_curator ["curator"],
        set_delegation ["delegation"],
        set_display ["display"],
        set_known_builtin_toolsets ["known_builtin_toolsets"],
        set_mcp_servers ["mcp_servers"],
        set_platform_toolsets ["platform_toolsets"],
        set_plugins ["plugins"],
        set_providers ["providers"],
        set_stt ["stt"],
    }
    Display {
        set_platforms ["platforms"],
    }
    Entry {
        set_enabled ["enabled"] => false,
    }
    Plugins {
        set_enabled ["enabled"],
    }
    PluginsCfg {
        set_enabled ["enabled"],
    }
    Preset {
        set_reference_models ["reference_models"],
    }
    RawAgent {
        set_system_prompt ["system_prompt"] => "",
    }
    RawAux {
        set_curator ["curator"],
    }
    RawDeleg {
        set_max_concurrent_children ["max_concurrent_children"],
    }
    RawDisplay {
        set_personality ["personality"] => "",
    }
    Results {
        set_failed_step ["failed_step"],
        set_failed_warning ["failed_warning"],
    }
    Slot {
        set_model ["model"],
    }
    Sub {
        set_write_approval ["write_approval"],
    }
    Target {
        set_model ["model"],
        set_tool_progress ["tool_progress"],
    }
}

crate::native::inputs::checks! {
    Live {
        model_is_not_gpt_live_1 ["model"] ne => "gpt-live-1",
        model_is_not_gpt_live_1_1 ["model"] ne => "gpt-live-1.1",
    }
    Raw {
        verify_on_stop_is_true ["verify_on_stop"] eq => true,
    }
    Section {
        cache_ttl_is_not_5m ["cache_ttl"] ne => "5m",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unversioned_preserves_security_and_runs_legacy_steps() {
        let raw = json!({"mcp_servers":{"demo":{"disabled":"yes","enabled":true}},
            "memory":{"write_mode":"approve"},"lsp":{"enabled":true,"install_strategy":"auto"}});
        let plan = plan_migrations(&raw, 63, &MigrationInputs::default()).unwrap();
        assert_eq!(raw["mcp_servers"]["demo"]["enabled"], true);
        assert_eq!(plan.document["mcp_servers"]["demo"]["enabled"], false);
        assert_eq!(plan.document["memory"]["write_approval"], true);
        assert_eq!(plan.document["lsp"]["install_strategy"], "manual");
    }

    #[test]
    fn reject_unreadable_or_future_and_withhold_unsafe_stamp() {
        for version in [11, 64] {
            assert!(plan_migrations(
                &json!({"_config_version":version}),
                63,
                &MigrationInputs::default()
            )
            .is_err());
        }
        let plan = plan_migrations(
            &json!({"_config_version":51,"browser":{"backend":"off"}}),
            63,
            &MigrationInputs::default(),
        )
        .unwrap();
        assert!(plan.review.contains(&52));
        assert_eq!(plan.document["browser"]["backend"], "off");
        assert_eq!(plan.stamp_to, None);
        assert!(!plan.needs_write);
    }

    #[test]
    fn independent_repairs_run_even_when_current() {
        let raw = json!({"_config_version":63,"security":{"tirith_timeout":2},"paste_collapse_threshold":5});
        let plan = plan_migrations(&raw, 63, &MigrationInputs::default()).unwrap();
        assert_eq!(plan.changes, [50]);
        assert_eq!(plan.document["paste_collapse_threshold"], 5);
        assert!(!migration_due_for_doc(&plan.document, 63).unwrap());
    }
}
