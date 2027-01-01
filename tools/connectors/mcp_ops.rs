//! Launch plan and status projection. Never resolves or writes environment values.
use super::{
    mcp_launch::launch_target,
    targets::{
        env_var_refs, status_query_matches, validate_mcp_install_target, McpTarget, StatusFilter,
    },
};
use crate::tools::mcp::transport::Endpoint;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const LAUNCH_KEYS: &[&str] = &["url", "command", "args", "cwd", "headers", "env", "auth"];
pub struct McpInstallPlan {
    pub name: String,
    pub cfg: Value,
    pub launch: Value,
    pub is_update: bool,
    pub previous_target: Option<String>,
}
pub fn build_install_plan(
    target: &McpTarget,
    existing: Option<&Value>,
) -> Result<McpInstallPlan, &'static str> {
    validate_mcp_install_target(target)?;
    if target.cwd.is_some() {
        return Err("explicit working directory unsupported by transport");
    }
    let mut cfg = existing.cloned().unwrap_or_else(|| json!({}));
    let map = cfg.as_object_mut().ok_or("invalid server config")?;
    if ["headers", "auth", "env"].iter().any(|k| {
        map.get(*k)
            .is_some_and(|v| !v.is_null() && !v.as_object().is_some_and(|m| m.is_empty()))
    }) {
        return Err("host credentials require separate management");
    }
    for &key in LAUNCH_KEYS {
        map.remove(key);
    }
    let incoming = target.to_server_config();
    map.extend(incoming.as_object().ok_or("invalid endpoint")?.clone());
    Endpoint::parse(&target.name, &cfg)?;
    let previous_target = existing
        .and_then(launch_target)
        .and_then(|v| v["target"].as_str().map(str::to_owned));
    let mut launch = launch_target(&cfg).ok_or("missing launch target")?;
    if let Some(previous) = previous_target
        .as_deref()
        .filter(|s| launch["target"] != *s)
    {
        launch["previous_target"] = json!(previous)
    }
    Ok(McpInstallPlan {
        name: target.name.clone(),
        cfg,
        launch,
        is_update: existing.is_some(),
        previous_target,
    })
}
pub fn env_fields(keys: &[String], saved: &BTreeSet<String>, always_required: bool) -> Vec<Value> {
    keys.iter()
        .map(|key| {
            let keep = !always_required && saved.contains(key);
            let prompt = if keep {
                format!("{key} (saved locally, leave blank to keep)")
            } else {
                format!("Enter {key}")
            };
            json!({"name":key,"required":!keep,"secret":true,"default":"","prompt":prompt})
        })
        .collect()
}
pub fn rotatable_env_refs(cfg: &Value) -> Vec<String> {
    let mut refs = Vec::new();
    if let Some(s) = cfg["url"].as_str() {
        refs.push(s)
    }
    for section in ["env", "headers"] {
        if let Some(map) = cfg[section].as_object() {
            refs.extend(map.values().filter_map(Value::as_str))
        }
    }
    env_var_refs(refs)
}
pub fn normalize_mcp_state(row: &Value, cfg: &Value) -> (&'static str, Option<&'static str>) {
    if row["disabled"] == true {
        return ("disabled", Some("enable"));
    }
    if row["needs_auth"] == true {
        return ("needs_auth", Some("authorize"));
    }
    if row["credentials_rejected"] == true {
        let literal = cfg["headers"].as_object().is_some_and(|m| !m.is_empty())
            && rotatable_env_refs(cfg).is_empty();
        return ("needs_auth", (!literal).then_some("authorize"));
    }
    if row["connected"] == true || row["status"] == "lazy" {
        return ("connected", None);
    }
    if row["error"].as_str().is_some_and(|s| !s.is_empty()) || row["status"] == "failed" {
        return ("error", (row["transport"] == "http").then_some("authorize"));
    }
    ("not_connected", None)
}
pub fn build_mcp_status_rows(
    rows: &[Value],
    servers: &Value,
    names: &[String],
    filter: &StatusFilter,
    visible_count: &dyn Fn(&str) -> Option<usize>,
) -> Vec<Value> {
    rows.iter().filter_map(|row|{
        let name=row["name"].as_str().filter(|s|!s.is_empty())?;
        if !names.is_empty() && !names.iter().any(|n|n.eq_ignore_ascii_case(name)){return None}
        let count=visible_count(name)?;
        let transport=row["transport"].as_str().unwrap_or("unknown");
        let (state,action)=normalize_mcp_state(row,&servers[name]);
        if filter.state.as_deref().is_some_and(|s|s!=state) || !status_query_matches(filter.query.as_deref(),&[name,transport]){return None}
        let actual=row["tools"].as_array().map(Vec::len).or_else(||row["tools"].as_u64().or_else(||row["tool_count"].as_u64()).map(|n|n as usize)).unwrap_or(0);
        let mut out=json!({"name":name,"kind":"mcp","transport":transport,"state":state,"tool_count":count.min(actual)});
        if let Some(next)=action{out["next_action"]=json!(next)}
        if state=="error"{out["error"]=json!("MCP transport unavailable")}
        Some(out)
    }).collect()
}
#[test]
fn precedence_and_visibility() {
    assert_eq!(
        normalize_mcp_state(&json!({"connected":true,"disabled":true}), &Value::Null),
        ("disabled", Some("enable"))
    );
    assert_eq!(
        normalize_mcp_state(
            &json!({"credentials_rejected":true}),
            &json!({"headers":{"X":"literal"}})
        ),
        ("needs_auth", None)
    );
    let rows = [
        json!({"name":"hidden","tools":3}),
        json!({"name":"shown","tools":3}),
    ];
    let result = build_mcp_status_rows(&rows, &Value::Null, &[], &StatusFilter::default(), &|s| {
        (s == "shown").then_some(1)
    });
    assert_eq!(result.len(), 1);
    assert_eq!(result[0]["tool_count"], 1);
}

crate::hermes_cli::config::readers! {
    Cfg {
        url,
        command,
        args,
        env,
        cwd,
        auth,
    }
    Config {
        mcp_servers,
    }
    RawCfg {
        headers,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct McpInstallOutcome {
        probed_tools: Vec<String>,
        registered: bool,
        registration_error: String => "",
    }
}

pub fn lookup_approval_verbs(key: &str) -> Option<&'static str> {
    match key {
        "install" => Some("Install MCP server"),
        "enable" => Some("Enable MCP server"),
        "disable" => Some("Disable MCP server"),
        "remove" => Some("Remove MCP server"),
        "authorize" => Some("Authorize MCP server"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        connected,
        disabled,
        error,
        name || "",
        status,
        tool_count || 0,
        tools,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        enabled => true,
    }
    Existing {
        args,
        command,
        cwd,
        env,
        url,
    }
}

crate::native::inputs::required! {
    Cfg {
        url,
    }
    PrevLaunch {
        target,
    }
    Row {
        error,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Row {
        connected_or_status ["connected", "status"],
        error_or_status ["error", "status"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        args,
        command,
        cwd,
        env,
        url,
    }
    Config {
        mcp_servers,
    }
    Diff {
        added,
    }
    Launch {
        target,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_error ["error"],
        set_next_action ["next_action"],
    }
}

crate::native::inputs::checks! {
    Row {
        has_connected ["connected"] truthy,
        has_disabled ["disabled"] truthy,
        has_error ["error"] truthy,
        status_is_connecting ["status"] eq => "connecting",
        status_is_failed ["status"] eq => "failed",
        status_is_lazy ["status"] eq => "lazy",
    }
}
