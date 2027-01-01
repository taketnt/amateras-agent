use amateras_agent::gateway::platforms::api_server_runs::*;
use serde_json::{json, Value};

#[test]
fn text_admission_and_replay() {
    let c: Value = serde_json::from_str(include_str!("fixtures/runs.json")).unwrap();
    assert_eq!(
        run_user_message(&c["request"]["input"]).unwrap(),
        "進捗を確認してください"
    );
    assert_eq!(
        run_user_message(&json!([{"content":"one"},{"content":"two"}])).unwrap(),
        "two"
    );
    for bad in [json!(null), json!(""), json!([]), json!([{}])] {
        assert!(run_user_message(&bad).is_err());
    }
    assert_eq!(
        accepted_response("run_demo", "started", false),
        (c["accepted"].clone(), None)
    );
    assert_eq!(
        accepted_response("run_demo", "completed", true),
        (c["replay"].clone(), Some(("Idempotency-Replayed", "true")))
    );
    let mut response = json!({"object":"hermes.run","run_id":"run_demo","created_at":1700000000,"updated_at":1700000001});
    let fields = terminal_run_status(&json!({"final_response":"確認が完了しました。"}));
    response
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    assert_eq!(response, c["result"]);
}
#[test]
fn interrupted_and_partial_runs_never_report_success() {
    for (input, status) in [
        (json!({"interrupted":true,"failed":true}), "cancelled"),
        (json!({"failed":true}), "failed"),
        (json!({"partial":true}), "failed"),
        (json!({"completed":false}), "failed"),
    ] {
        let result = terminal_run_status(&input);
        assert_eq!(result["status"], status);
        assert_eq!(result["completed"], false);
        assert!(result.get("output").is_none());
    }
}
use amateras_agent::gateway::run::{
    is_gateway_hidden_reasoning_incomplete_turn as hidden,
    preserve_queued_followup_history_offset as carry,
    should_clear_resume_pending_after_turn as clear,
};

#[test]
fn result_fields_pending_guidance_survives_all_terminal_states() {
    for (input, status) in [
        (json!({}), "completed"),
        (json!({"failed":"yes"}), "failed"),
        (json!({"interrupted":1}), "cancelled"),
    ] {
        let mut input = input;
        input["pending_steer"] = json!("次は短く");
        let fields = terminal_run_status(&input);
        assert_eq!(fields["status"], status);
        assert_eq!(fields["pending_steer"], "次は短く");
    }
    assert!(terminal_run_status(&json!({"pending_steer":[]}))
        .get("pending_steer")
        .is_none());
}

#[test]
fn result_fields_only_explicit_false_prevents_completion() {
    for v in [Value::Null, json!(0), json!(""), json!(true)] {
        assert_eq!(
            terminal_run_status(&json!({"completed":v,"failed":[],"partial":{}}))["status"],
            "completed"
        );
    }
    let r = terminal_run_status(
        &json!({"partial":[1],"turn_exit_reason":"limit","final_response":"hidden"}),
    );
    assert_eq!(r["partial"], true);
    assert_eq!(r["turn_exit_reason"], "limit");
    assert!(r.get("output").is_none());
}

#[test]
fn result_fields_borrow_and_distinguish_absence() {
    let raw = json!({"final_response":null,"error":"","pending_steer":["a"]});
    let r = result_inputs::Result(&raw);
    assert!(r.final_response().is_null());
    assert_eq!(r.error(), "agent run failed");
    assert!(std::ptr::eq(r.pending_steer(), &raw["pending_steer"]));
    assert_eq!(result_inputs::Result(&json!({})).final_response(), "");
}

#[test]
fn resume_result_excludes_failed_and_interrupted_turns() {
    for v in [
        json!(null),
        json!([]),
        json!({"error":"failed"}),
        json!({"completed":false}),
        json!({"failed":1}),
        json!({"partial":true}),
        json!({"interrupted":true}),
    ] {
        assert!(!clear(&v), "{v}");
    }
    assert!(clear(&json!({"completed":true,"error":""})));
    assert!(clear(&json!({})));
}

#[test]
fn resume_result_distinguishes_sentinel_from_real_output() {
    let msg = "Turn REMAINED incomplete after 3 retries";
    let mut r = json!({"partial":true,"error":msg});
    assert!(hidden(&r));
    r["final_response"] = json!(format!(" {msg} "));
    assert!(hidden(&r));
    r["final_response"] = json!("visible");
    assert!(!hidden(&r));
    r["final_response"] = Value::Null;
    for key in ["failed", "interrupted"] {
        r[key] = json!(true);
        assert!(!hidden(&r));
        r[key] = json!(false);
    }
    r["error"] = json!("timeout");
    assert!(!hidden(&r));
}

#[test]
fn resume_result_preserves_earliest_followup() {
    let first = json!({"history_offset":5});
    let next = carry(&first, json!({"history_offset":8,"text":"kept"}));
    assert_eq!(next, json!({"history_offset":5,"text":"kept"}));
    assert_eq!(carry(&next, json!({})), first);
    assert_eq!(
        carry(&next, json!({"history_offset":3}))["history_offset"],
        3
    );
    assert_eq!(carry(&next, json!(null)), Value::Null);
    assert_eq!(carry(&json!({"history_offset":"5"}), json!({})), json!({}));
}
