//! Local event bridge. Inventory and delivery are confined to the active plugin.
pub use super::plugin_rpc::plugin_event_name;
use super::plugin_rpc::{ClientHost, PluginRpc};
use super::plugin_sdk::services::{Service, Services};
use crate::gateway::platform_registry::core_ships_platform;
pub use crate::gateway::session_plugin_rpc::PLUGIN_EVENT_PREFIX;
use crate::tools::mcp::transport::sensitive_arguments;
use serde_json::{json, Value};

pub fn event_payload(payload: Option<&Value>) -> Result<Value, &'static str> {
    match payload {
        None | Some(Value::Null) => Ok(json!({})),
        Some(v) if v.is_object() && !sensitive_arguments(v) => Ok(v.clone()),
        _ => Err("invalid event payload"),
    }
}

pub fn emit_plugin_session_event(
    rpc: &PluginRpc<'_>,
    host: &impl ClientHost,
    session_id: &str,
    event: &str,
    payload: Option<&Value>,
) -> Result<bool, &'static str> {
    if session_id.trim().is_empty() {
        return Err("missing session");
    }
    Ok(rpc.emit_to_session(host, session_id, event, &event_payload(payload)?))
}

pub fn broadcast_plugin_event(
    services: Services<'_>,
    event: &str,
    payload: Option<&Value>,
) -> Result<Value, &'static str> {
    // The service binds the actual namespace from the active plugin identity.
    plugin_event_name("local", event)?;
    services.invoke(
        Service::Events,
        &json!({"action":"broadcast","event":event,"payload":event_payload(payload)?}),
    )
}

pub fn subagent_event(phase: &str, args: &Value) -> Result<Value, &'static str> {
    let mut v =
        json!({"phase":phase,"parent_turn_id":args["parent_turn_id"].as_str().unwrap_or("")});
    for k in ["parent_session_id", "child_session_id", "child_role"] {
        v[k] = json!(args[k].as_str());
    }
    match phase {
        "start" => {}
        "stop" => {
            v["status"] = json!(args["child_status"].as_str());
            v["duration_ms"] = json!(args["duration_ms"].as_u64());
        }
        _ => return Err("invalid subagent phase"),
    }
    Ok(v)
}

pub fn recent_sessions(services: Services<'_>, limit: usize) -> Result<Vec<Value>, &'static str> {
    let response = services.invoke(
        Service::Sessions,
        &json!({"action":"recent_sessions","limit":limit}),
    )?;
    Ok(response.as_array().ok_or("invalid session list")?.iter().take(limit).filter_map(|row| {
        let id = row["session_id"].as_str()?;
        Some(json!({"session_id":id,"title":row["title"].as_str(),"source":row["source"].as_str(),
            "message_count":row["message_count"].as_u64().unwrap_or(0)}))
    }).collect())
}

/// Host inventory is already visibility-filtered. Never trigger discovery here.
pub fn inventory(services: Services<'_>) -> Result<Value, &'static str> {
    let mut view = services.inventory()?;
    if !view.is_object() {
        return Err("invalid inventory");
    }
    for (k, key) in [("plugins", "key"), ("tools", "name"), ("platforms", "name")] {
        if let Some(rows) = view[k].as_array_mut() {
            if k == "platforms" {
                rows.retain(|r| {
                    r["name"]
                        .as_str()
                        .is_some_and(|s| s != "api_server" && core_ships_platform(s))
                });
            }
            rows.sort_by(|a, b| a[key].as_str().cmp(&b[key].as_str()));
        }
    }
    Ok(view)
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct SessionSummary {
        session_id: String,
        title: Option<String>,
        source: String,
        message_count: i64,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct RegisteredTool {
        name: String,
        toolset: String,
        description: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct RegisteredPlugin {
        key: String,
        name: String,
        version: String,
        kind: String,
        enabled: bool,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct RegisteredPlatform {
        name: String,
        plugin_name: String => "",
    }
}

crate::native::patterns::compiled!(PLUGIN_ID_PATTERN, r#"^[a-z0-9_-]{1,64}$"#);

crate::native::patterns::compiled!(EVENT_PATTERN, r#"^[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*$"#);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_events_and_projects_stop_fields() {
        assert_eq!(
            plugin_event_name("p", "turn.end").unwrap(),
            "plugin.p.turn.end"
        );
        assert!(plugin_event_name("p", "a..b").is_err());
        assert!(event_payload(Some(&json!([]))).is_err());
        let stop =
            subagent_event("stop", &json!({"child_status":"done","private":"excluded"})).unwrap();
        assert_eq!(stop["status"], "done");
        assert!(stop.get("private").is_none());
    }
}
