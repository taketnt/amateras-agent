use amateras_agent::{
    agent::{
        interrupt_control::{InterruptControl, SteerPart},
        prompt_builder::steer_user_row,
        turn_iteration_prep::has_live_tool_tail,
    },
    session_rules::turns::*,
    Agent, Provider,
};
use serde_json::{json, Value};
use std::sync::Arc;
fn part(text: &str) -> SteerPart {
    SteerPart {
        ticket: Some(text.into()),
        submission: Some(format!("id-{text}")),
        ..SteerPart::new(text)
    }
}
struct Model {
    control: Arc<InterruptControl>,
    seen: Vec<Vec<Value>>,
    fail: bool,
}
impl Provider for Model {
    fn complete(&mut self, history: &[Value]) -> Result<Value, String> {
        self.seen.push(history.to_vec());
        if self.seen.len() == 1 {
            self.control.steer(part("first"));
            self.control.steer(part("next"));
            return Ok(serde_json::from_str(
                include_str!("../examples/replies.jsonl")
                    .lines()
                    .next()
                    .unwrap(),
            )
            .unwrap());
        }
        if self.fail {
            return Err("transport unavailable".into());
        }
        Ok(json!({"role":"assistant","content":"done"}))
    }
}
fn model(a: &Agent) -> Model {
    Model {
        control: a.interrupts.clone(),
        seen: vec![],
        fail: false,
    }
}
#[test]
fn turn_delivers_after_tool_once() {
    let mut a = Agent::default();
    let mut m = model(&a);
    assert_eq!(a.turn("start", &mut m, 4).unwrap(), "done");
    let request = &m.seen[1];
    let row = request.last().unwrap();
    assert_eq!(row["role"], "user");
    assert_eq!(row["display_kind"], "steer");
    assert_eq!(steer_display_text(row).unwrap(), "first\nnext");
    assert_eq!(
        row["display_metadata"]["submission_ids"],
        json!(["id-first", "id-next"])
    );
    assert!(!row.to_string().contains("_amateras_steer_stage_id"));
    assert_eq!(request[request.len() - 2]["role"], "tool");
    assert_eq!(request[request.len() - 2], a.history()[2]);
    assert_eq!(a.history()[3], *row);
    assert_eq!(a.interrupts.steer_evidence("first"), Some("consumed"));
    a.turn("again", &mut m, 2).unwrap();
    assert_eq!(
        m.seen[2]
            .iter()
            .filter(|r| r["display_kind"] == "steer")
            .count(),
        1
    );
}
#[test]
fn turn_no_budget_keeps_queue() {
    let mut a = Agent::default();
    let mut m = model(&a);
    let _ = a.turn("start", &mut m, 1);
    assert_eq!(m.seen.len(), 1);
    assert_eq!(a.interrupts.reconcile_steer_tickets()["next"], "pending");
    assert!(a.interrupts.withdraw_steer("next"));
    assert_eq!(a.interrupts.drain_pending(false).unwrap(), "first");
}
#[test]
fn turn_failed_transport_retains_evidence() {
    let mut a = Agent::default();
    let mut m = model(&a);
    m.fail = true;
    assert!(a.turn("start", &mut m, 3).is_err());
    assert_eq!(
        a.interrupts.steer_evidence("next"),
        Some("needs_confirmation")
    );
    assert_eq!(
        a.history()
            .iter()
            .filter(|r| r["display_kind"] == "steer")
            .count(),
        1
    );
}
#[test]
fn row_stages_are_independent() {
    let c = InterruptControl::default();
    let stage = |text: &str| {
        c.steer(part(text));
        let mut row = steer_user_row(&c.drain_pending(false).unwrap());
        c.stage_row(false, text, &mut row);
        vec![row]
    };
    let mut a = stage("a");
    let mut b = stage("b");
    c.note_model_dispatch(&mut a);
    c.note_model_response();
    assert_eq!(c.reconcile_steer_tickets()["a"], "consumed");
    assert_eq!(c.reconcile_steer_tickets()["b"], "pending");
    assert_eq!(c.take_back_undispatched_steers(&mut b), 1);
    assert!(b.is_empty());
    assert_eq!(c.drain_pending(false).unwrap(), "b");
}
#[test]
fn row_legacy_and_multipart() {
    let mut r = json!({"role":"user","display_kind":"steer","content":"prompt","api_content":"[OUT-OF-BAND USER MESSAGE old]\n retry \n[/OUT-OF-BAND USER MESSAGE]"});
    assert_eq!(sidecar_steer_text(&r), Some("retry"));
    assert_eq!(amateras_agent::persistence::sqlite::conversation::_store::replayed_user::canonical_replayed_user_content(&r).0,"retry");
    r["content"] = json!([{"text":STEER_MARKER_OPEN},{"type":"image","text":"skip"},{"input_text":"new"},STEER_MARKER_CLOSE]);
    assert_eq!(sidecar_steer_text(&r), None);
    assert_eq!(steer_display_text(&r).unwrap(), "new");
    assert_eq!(steer_marker_text(STEER_MARKER_OPEN), None);
}
#[test]
fn row_orphans_do_not_trigger_delivery() {
    let mut rows = vec![json!({"role":"tool","_projected_orphan":true})];
    assert!(!has_live_tool_tail(&rows));
    rows.insert(0, json!({"role":"tool"}));
    assert!(has_live_tool_tail(&rows));
    rows.push(steer_user_row("once"));
    assert!(!has_live_tool_tail(&rows));
}
