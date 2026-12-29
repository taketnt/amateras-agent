//! Admission-owned follow-ups must cross the receipt boundary exactly once.
use super::turn_context::TurnContext;
use serde_json::Value;
pub fn stale_goal(
    session_id: &str,
    event: Option<&Value>,
    is_goal: impl Fn(&Value) -> bool,
    still_active: impl Fn(&str, &Value) -> bool,
) -> bool {
    event.is_some_and(|e| is_goal(e) && !still_active(session_id, &e["_goal_round"]))
}
pub fn defers_to_admission(deferred_session: Option<&str>) -> bool {
    deferred_session.is_some()
}
#[derive(Debug, PartialEq)]
pub enum Followup {
    DiscardStaleGoal,
    ReturnSteerOnReceipt {
        session_key: String,
        text: String,
    },
    Requeue {
        session_key: String,
        source: Value,
        event: Option<Value>,
        text: Option<String>,
    },
    Continue,
    Superseded,
}
pub fn finish_without_recursion(
    ctx: &TurnContext,
    deferred_session: Option<&str>,
    event: Option<Value>,
    pending: Option<String>,
    stale: bool,
    adapter_drains: bool,
) -> Followup {
    if !ctx.still_current() {
        return Followup::Superseded;
    }
    if stale {
        return Followup::DiscardStaleGoal;
    }
    if !defers_to_admission(deferred_session) {
        return Followup::Continue;
    }
    let key = ctx.session_key();
    if event.is_none() && !key.is_empty() && !adapter_drains {
        if let Some(text) = pending.as_ref().filter(|s| !s.is_empty()) {
            return Followup::ReturnSteerOnReceipt {
                session_key: key.into(),
                text: text.clone(),
            };
        }
    }
    Followup::Requeue {
        session_key: key.into(),
        source: ctx.source.clone(),
        event,
        text: pending,
    }
}
