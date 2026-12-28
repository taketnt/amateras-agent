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
