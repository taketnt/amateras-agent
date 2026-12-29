//! Snapshot the current generation only. Outstanding approvals take precedence.
use serde_json::Value;
pub fn bot_chat_state(
    retiring: bool,
    draining: bool,
    live: Option<&Value>,
    controls: &[Value],
) -> &'static str {
    if retiring || draining {
        return "paused";
    }
    let Some(handle) = live.filter(|v| v["execution_state"] == "running") else {
        return "idle";
    };
    let waiting = |kind: &str| {
        controls.iter().any(|p| {
            p["kind"] == kind
                && (p["session_id"].is_null() || p["session_id"] == handle["session_id"])
                && (p["execution_generation"].is_null()
                    || p["execution_generation"] == handle["execution_generation"])
        })
    };
    if waiting("approval") {
        "waiting_approval"
    } else if waiting("clarify") {
        "waiting_clarify"
    } else {
        "working"
    }
}
