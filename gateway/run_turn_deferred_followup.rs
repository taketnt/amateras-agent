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

#[test]
fn deferred_steering_respects_stale_goals_and_turn_ownership() {
    use crate::persistence::authority::admissions::{
        AdmissionIntent, AdmissionRecord, AdmissionStatus,
    };
    use serde_json::json;
    let claim = AdmissionRecord {
        seq: 1,
        admission_id: "a".into(),
        request_id: "r".into(),
        principal_id: "p".into(),
        target_session_id: "s".into(),
        payload: Default::default(),
        intent: AdmissionIntent::Queue,
        status: AdmissionStatus::Started,
        outcome: None,
        owner_epoch: Some(1),
        generation: Some(2),
        started_at: None,
    };
    let ctx = TurnContext::from_claim(
        &claim,
        1,
        "k",
        json!({}),
        &json!({"text":"start"}),
        std::sync::Arc::new(|_, _, _| true),
    )
    .unwrap();
    let event = json!({"_goal_round":1});
    assert!(stale_goal(
        "s",
        Some(&event),
        |_| true,
        |sid, round| sid == "s" && round == 2
    ));
    let decide = |deferred, stale, drains| {
        finish_without_recursion(&ctx, deferred, None, Some("next".into()), stale, drains)
    };
    assert_eq!(decide(None, true, false), Followup::DiscardStaleGoal);
    assert_eq!(decide(None, false, false), Followup::Continue);
    assert_eq!(
        decide(Some("s"), false, false),
        Followup::ReturnSteerOnReceipt {
            session_key: "k".into(),
            text: "next".into()
        }
    );
    assert!(matches!(
        decide(Some("s"), false, true),
        Followup::Requeue { .. }
    ));
    ctx.abandon();
    assert_eq!(decide(Some("s"), false, false), Followup::Superseded);
}
