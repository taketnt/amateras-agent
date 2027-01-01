//! Explicitly registered host methods and session-scoped client requests.
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub const PLUGIN_EVENT_PREFIX: &str = "plugin.";
pub fn resolve_plugin_rpc<T>(method: &str, lookup: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    if !method.starts_with(PLUGIN_EVENT_PREFIX) {
        return None;
    }
    lookup(method)
}

pub fn call_plugin_rpc(
    method: &str,
    params: &Value,
    serving: bool,
    capabilities: &[&str],
    authorize: impl FnOnce(&str, &str) -> bool,
    handler: impl FnOnce(&str, &Value, Option<&str>) -> Result<Value, String>,
) -> Result<Value, &'static str> {
    if !serving {
        return Err("runtime_coordination_required");
    }
    if !params.is_object() || !method.starts_with(PLUGIN_EVENT_PREFIX) {
        return Err("invalid_params");
    }
    let sid = match params.get("session_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.as_str()).filter(|s| !s.is_empty()),
        _ => return Err("invalid_params"),
    };
    if !capabilities.contains(&"session:control") || !authorize(method, sid.unwrap_or_default()) {
        return Err("permission_denied");
    }
    handler(method, params, sid).map_err(|_| "plugin_rpc_failed")
}
pub fn find_live<'a>(
    session_id: &str,
    sessions: &'a [(String, Option<String>)],
) -> Option<&'a str> {
    sessions
        .iter()
        .find(|(k, _)| k == session_id)
        .or_else(|| {
            sessions
                .iter()
                .find(|(_, child)| child.as_deref() == Some(session_id))
        })
        .map(|(key, _)| key.as_str())
}
pub fn publish_session_event(
    session_id: &str,
    event: &str,
    payload: &Value,
    sessions: &[(String, Option<String>)],
    publish: impl FnOnce(&str, &str, &Value) -> bool,
) -> bool {
    find_live(session_id, sessions).is_some_and(|key| publish(key, event, payload))
}
pub enum ClientReply {
    Result(Value),
    Error(i64, String),
    Disconnected,
}
pub fn ask_session_client(
    session_id: &str,
    sessions: &[(String, Option<String>)],
    params: &Value,
    timeout: Duration,
    targets: &[(u64, bool)],
    interrupted: impl Fn() -> bool,
    mut ask: impl FnMut(&str, u64, &str, &Value, Duration) -> ClientReply,
) -> Option<Value> {
    let key = find_live(session_id, sessions)?;
    let start = Instant::now();
    for &(target, closed) in targets {
        let remaining = timeout.checked_sub(start.elapsed())?;
        if remaining.is_zero() || interrupted() {
            return None;
        }
        if closed {
            continue;
        }
        match ask(key, target, "plugin.request", params, remaining) {
            ClientReply::Result(v) => return Some(v),
            ClientReply::Disconnected => return None,
            ClientReply::Error(4404 | -32601, _) => continue,
            ClientReply::Error(_, message) => {
                return Some(json!({"ok":false,"error":if message.is_empty(){
                "the window refused the request"}else{message.as_str()}}))
            }
        }
    }
    None
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        code,
        message || "the window refused the request",
    }
}
