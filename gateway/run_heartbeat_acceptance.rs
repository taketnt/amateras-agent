//! Admission and ownership checks for explicitly configured heartbeat schedules.
use serde_json::{json, Value};
pub fn heartbeat_owner_is_current(expected: &str, current: Option<(&str, bool)>) -> bool {
    expected.is_empty() || current.is_some_and(|(sid, suspended)| !suspended && sid == expected)
}
pub fn resolve_heartbeat_owner<E>(
    event: &mut Value,
    resolved: &str,
    current: Option<(&str, bool)>,
    tip: impl FnOnce(&str) -> Result<String, E>,
) -> Result<bool, E> {
    let Some(expected) = event["_heartbeat_session_id"]
        .as_str()
        .filter(|s| !s.is_empty())
    else {
        return Ok(true);
    };
    if expected != resolved && tip(expected)? != resolved {
        return Ok(false);
    }
    event["_heartbeat_resolved_session_id"] = json!(resolved);
    Ok(heartbeat_owner_is_current(resolved, current))
}
pub fn settle_heartbeat_attempt(event: &Value, abandon: impl FnOnce()) {
    if event["_heartbeat_execution_started"] != true {
        abandon()
    }
}
pub struct Heartbeat<'a> {
    pub source: &'a Value,
    pub session: &'a str,
    pub route: &'a str,
    pub due: bool,
    pub served: bool,
    pub missing_committed_input: bool,
}
pub struct Fire {
    pub prompt: String,
    pub created_at: Value,
    pub count: u64,
}
pub fn admit_heartbeat<E>(
    h: Heartbeat<'_>,
    pending: &[Value],
    due_prompt: impl FnOnce() -> Option<Fire>,
    admit: impl FnOnce(&mut Value, &str) -> Result<(), E>,
    refund: impl FnOnce(),
) -> Result<bool, E> {
    if !h.served
        || !h.due
        || pending.iter().any(|v| {
            v["native_text_v1"]["automation"]["heartbeat"] == true
                || v["local_automation_v1"]["heartbeat"] == true
        })
    {
        return Ok(true);
    }
    if h.missing_committed_input {
        return Ok(false);
    }
    let Some(fire) = due_prompt() else {
        return Ok(true);
    };
    let id = json!(["heartbeat", h.session, fire.created_at, fire.count]).to_string();
    let mut event = json!({"text":fire.prompt,"source":h.source,"internal":true,"message_id":id,"metadata":{"gateway_session_key":h.route,"gateway_session_id":h.session},"_heartbeat_session_id":h.session});
    if let Err(error) = admit(&mut event, &id) {
        if event["_gateway_accepted"] != true {
            refund()
        }
        return Err(error);
    }
    Ok(true)
}
