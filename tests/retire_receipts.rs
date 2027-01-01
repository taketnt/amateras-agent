#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/reset.rs"]
pub mod reset;
use fixture::*;
use reset::*;
#[path = "transfer/retirement.rs"]
pub mod retirement;
use amateras_agent::persistence::{
    core::{
        fences::{AuthorityEpoch, ExecutionGeneration},
        identity::SessionId,
    },
    sqlite::workers::_receipt::apply_worker_receipt,
    workers::executions::{WorkerExecutionId, WorkerOperation},
};
use retirement::*;
mod admission {
    use super::*;
    fn check(intent: &str, outcome: &str, shape: &str, codec: &str) {
        let mut db = ready();
        terminal(&db, &root());
        let payload = match shape {
            "text" => json!({"text":"private"}),
            "image" => json!({"api_turn_v1":{"media":[{"path":"cache/photo.png"}]}}),
            "raw" => json!({"nested":{"prompt":"private"}}),
            _ => json!({}),
        };
        db.execute(
            "UPDATE session_admissions SET payload_json=?,intent=?,outcome=?",
            params![payload.to_string(), intent, outcome],
        )
        .unwrap();
        let key = format!("{RESULT_PREFIX}ad");
        if codec == "encoded" {
            let mut record = meta(&db, &key).unwrap();
            record["result"]["messages"] = json!([{"role":"assistant","content":"kept"}]);
            db.execute(
                "UPDATE state_meta SET value=? WHERE key=?",
                params![encode_result(record).to_string(), key],
            )
            .unwrap();
        }
        remove(&mut db, &root(), false, true).unwrap();
        let row = meta(&db, &format!("{ADMISSION_PREFIX}ad")).unwrap();
        assert_eq!(row["payload_json"], "{}");
        assert_eq!(row["lineage_json"], "[]");
        assert_eq!(row["payload_digest"], "keep");
        assert_eq!(row["intent"], intent);
        assert_eq!(row["outcome"], outcome);
        assert_eq!(row["target_session_id"], root());
        assert_eq!(row["status"], "terminal");
        assert!(row["retired_at"].as_f64().unwrap() > 0.);
        assert_eq!(
            meta(&db, &identity_key("owner", &root(), "req")).unwrap(),
            "ad"
        );
        let result = load_result(&meta(&db, &key).unwrap().to_string()).unwrap();
        assert_eq!(
            result["result"],
            json!({"messages":[],"final_response":"kept","usage":5})
        );
        assert_eq!(count(&db, "SELECT count(*) FROM session_admissions"), 0);
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM state_meta WHERE key GLOB 'gateway.media.retired.v1.*'"
            ),
            i64::from(shape == "image")
        );
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(
        queue_completed_text_plain,
        "queue",
        "completed",
        "text",
        "plain"
    );
    case!(
        queue_completed_text_encoded,
        "queue",
        "completed",
        "text",
        "encoded"
    );
    case!(
        queue_completed_image_plain,
        "queue",
        "completed",
        "image",
        "plain"
    );
    case!(
        queue_completed_image_encoded,
        "queue",
        "completed",
        "image",
        "encoded"
    );
    case!(
        queue_completed_empty_plain,
        "queue",
        "completed",
        "empty",
        "plain"
    );
    case!(
        queue_completed_empty_encoded,
        "queue",
        "completed",
        "empty",
        "encoded"
    );
    case!(
        queue_completed_raw_plain,
        "queue",
        "completed",
        "raw",
        "plain"
    );
    case!(
        queue_completed_raw_encoded,
        "queue",
        "completed",
        "raw",
        "encoded"
    );
    case!(queue_failed_text_plain, "queue", "failed", "text", "plain");
    case!(
        queue_failed_text_encoded,
        "queue",
        "failed",
        "text",
        "encoded"
    );
    case!(
        queue_failed_image_plain,
        "queue",
        "failed",
        "image",
        "plain"
    );
    case!(
        queue_failed_image_encoded,
        "queue",
        "failed",
        "image",
        "encoded"
    );
    case!(
        queue_failed_empty_plain,
        "queue",
        "failed",
        "empty",
        "plain"
    );
    case!(
        queue_failed_empty_encoded,
        "queue",
        "failed",
        "empty",
        "encoded"
    );
    case!(queue_failed_raw_plain, "queue", "failed", "raw", "plain");
    case!(
        queue_failed_raw_encoded,
        "queue",
        "failed",
        "raw",
        "encoded"
    );
    case!(
        queue_interrupted_text_plain,
        "queue",
        "interrupted",
        "text",
        "plain"
    );
    case!(
        queue_interrupted_text_encoded,
        "queue",
        "interrupted",
        "text",
        "encoded"
    );
    case!(
        queue_interrupted_image_plain,
        "queue",
        "interrupted",
        "image",
        "plain"
    );
    case!(
        queue_interrupted_image_encoded,
        "queue",
        "interrupted",
        "image",
        "encoded"
    );
    case!(
        queue_interrupted_empty_plain,
        "queue",
        "interrupted",
        "empty",
        "plain"
    );
    case!(
        queue_interrupted_empty_encoded,
        "queue",
        "interrupted",
        "empty",
        "encoded"
    );
    case!(
        queue_interrupted_raw_plain,
        "queue",
        "interrupted",
        "raw",
        "plain"
    );
    case!(
        queue_interrupted_raw_encoded,
        "queue",
        "interrupted",
        "raw",
        "encoded"
    );
    case!(
        steer_completed_text_plain,
        "steer",
        "completed",
        "text",
        "plain"
    );
    case!(
        steer_completed_text_encoded,
        "steer",
        "completed",
        "text",
        "encoded"
    );
    case!(
        steer_completed_image_plain,
        "steer",
        "completed",
        "image",
        "plain"
    );
    case!(
        steer_completed_image_encoded,
        "steer",
        "completed",
        "image",
        "encoded"
    );
    case!(
        steer_completed_empty_plain,
        "steer",
        "completed",
        "empty",
        "plain"
    );
    case!(
        steer_completed_empty_encoded,
        "steer",
        "completed",
        "empty",
        "encoded"
    );
    case!(
        steer_completed_raw_plain,
        "steer",
        "completed",
        "raw",
        "plain"
    );
    case!(
        steer_completed_raw_encoded,
        "steer",
        "completed",
        "raw",
        "encoded"
    );
    case!(steer_failed_text_plain, "steer", "failed", "text", "plain");
    case!(
        steer_failed_text_encoded,
        "steer",
        "failed",
        "text",
        "encoded"
    );
    case!(
        steer_failed_image_plain,
        "steer",
        "failed",
        "image",
        "plain"
    );
    case!(
        steer_failed_image_encoded,
        "steer",
        "failed",
        "image",
        "encoded"
    );
    case!(
        steer_failed_empty_plain,
        "steer",
        "failed",
        "empty",
        "plain"
    );
    case!(
        steer_failed_empty_encoded,
        "steer",
        "failed",
        "empty",
        "encoded"
    );
    case!(steer_failed_raw_plain, "steer", "failed", "raw", "plain");
    case!(
        steer_failed_raw_encoded,
        "steer",
        "failed",
        "raw",
        "encoded"
    );
    case!(
        steer_interrupted_text_plain,
        "steer",
        "interrupted",
        "text",
        "plain"
    );
    case!(
        steer_interrupted_text_encoded,
        "steer",
        "interrupted",
        "text",
        "encoded"
    );
    case!(
        steer_interrupted_image_plain,
        "steer",
        "interrupted",
        "image",
        "plain"
    );
    case!(
        steer_interrupted_image_encoded,
        "steer",
        "interrupted",
        "image",
        "encoded"
    );
    case!(
        steer_interrupted_empty_plain,
        "steer",
        "interrupted",
        "empty",
        "plain"
    );
    case!(
        steer_interrupted_empty_encoded,
        "steer",
        "interrupted",
        "empty",
        "encoded"
    );
    case!(
        steer_interrupted_raw_plain,
        "steer",
        "interrupted",
        "raw",
        "plain"
    );
    case!(
        steer_interrupted_raw_encoded,
        "steer",
        "interrupted",
        "raw",
        "encoded"
    );
    case!(
        redirect_completed_text_plain,
        "redirect",
        "completed",
        "text",
        "plain"
    );
    case!(
        redirect_completed_text_encoded,
        "redirect",
        "completed",
        "text",
        "encoded"
    );
    case!(
        redirect_completed_image_plain,
        "redirect",
        "completed",
        "image",
        "plain"
    );
    case!(
        redirect_completed_image_encoded,
        "redirect",
        "completed",
        "image",
        "encoded"
    );
    case!(
        redirect_completed_empty_plain,
        "redirect",
        "completed",
        "empty",
        "plain"
    );
    case!(
        redirect_completed_empty_encoded,
        "redirect",
        "completed",
        "empty",
        "encoded"
    );
    case!(
        redirect_completed_raw_plain,
        "redirect",
        "completed",
        "raw",
        "plain"
    );
    case!(
        redirect_completed_raw_encoded,
        "redirect",
        "completed",
        "raw",
        "encoded"
    );
    case!(
        redirect_failed_text_plain,
        "redirect",
        "failed",
        "text",
        "plain"
    );
    case!(
        redirect_failed_text_encoded,
        "redirect",
        "failed",
        "text",
        "encoded"
    );
    case!(
        redirect_failed_image_plain,
        "redirect",
        "failed",
        "image",
        "plain"
    );
    case!(
        redirect_failed_image_encoded,
        "redirect",
        "failed",
        "image",
        "encoded"
    );
    case!(
        redirect_failed_empty_plain,
        "redirect",
        "failed",
        "empty",
        "plain"
    );
    case!(
        redirect_failed_empty_encoded,
        "redirect",
        "failed",
        "empty",
        "encoded"
    );
    case!(
        redirect_failed_raw_plain,
        "redirect",
        "failed",
        "raw",
        "plain"
    );
    case!(
        redirect_failed_raw_encoded,
        "redirect",
        "failed",
        "raw",
        "encoded"
    );
    case!(
        redirect_interrupted_text_plain,
        "redirect",
        "interrupted",
        "text",
        "plain"
    );
    case!(
        redirect_interrupted_text_encoded,
        "redirect",
        "interrupted",
        "text",
        "encoded"
    );
    case!(
        redirect_interrupted_image_plain,
        "redirect",
        "interrupted",
        "image",
        "plain"
    );
    case!(
        redirect_interrupted_image_encoded,
        "redirect",
        "interrupted",
        "image",
        "encoded"
    );
    case!(
        redirect_interrupted_empty_plain,
        "redirect",
        "interrupted",
        "empty",
        "plain"
    );
    case!(
        redirect_interrupted_empty_encoded,
        "redirect",
        "interrupted",
        "empty",
        "encoded"
    );
    case!(
        redirect_interrupted_raw_plain,
        "redirect",
        "interrupted",
        "raw",
        "plain"
    );
    case!(
        redirect_interrupted_raw_encoded,
        "redirect",
        "interrupted",
        "raw",
        "encoded"
    );
}
mod worker_replay {
    use super::*;
    fn check(case: &str, kind: &str) {
        let mut db = ready();
        worker(&db, &root(), "terminal");
        db.execute("UPDATE worker_executions SET kind=?", [kind])
            .unwrap();
        remove(&mut db, &root(), false, true).unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM worker_executions"), 0);
        assert_eq!(count(&db, "SELECT count(*) FROM worker_receipts"), 0);
        assert!(meta(&db, "worker-annotations:job:1:1").is_none());
        let row = meta(&db, &format!("{WORKER_PREFIX}job")).unwrap();
        assert_eq!(row["kind"], kind);
        assert_eq!(row["receipts"][0]["result_json"], Value::Null);
        assert!(!row.to_string().contains("private"));
        let op = WorkerOperation {
            epoch: AuthorityEpoch::new(if case == "epoch" { 3 } else { 4 }),
            execution_id: WorkerExecutionId("job".into()),
            session_id: SessionId(if case == "session" {
                "wrong".into()
            } else {
                root()
            }),
            generation: ExecutionGeneration::new(u64::from(case == "generation")),
            sequence: match case {
                "sequence" => 3,
                "read" => 1,
                _ => 2,
            },
        };
        let name = match case {
            "read" => "session.read",
            "other" => "session.write",
            _ => "execution.finish",
        };
        let payload = if case == "payload" {
            json!({"different":true})
        } else {
            json!({})
        };
        let result = apply_worker_receipt(&mut db, &op, name, &payload, |_, _, _| {
            panic!("must never execute after deletion")
        });
        if case == "finish" {
            assert_eq!(result.unwrap(), json!({"closed":true}))
        } else {
            assert!(result.is_err())
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(finish_compute, "finish", "compute");
    case!(finish_cron, "finish", "cron");
    case!(finish_kanban, "finish", "kanban");
    case!(finish_child, "finish", "child");
    case!(read_compute, "read", "compute");
    case!(read_cron, "read", "cron");
    case!(read_kanban, "read", "kanban");
    case!(read_child, "read", "child");
    case!(other_compute, "other", "compute");
    case!(other_cron, "other", "cron");
    case!(other_kanban, "other", "kanban");
    case!(other_child, "other", "child");
    case!(sequence_compute, "sequence", "compute");
    case!(sequence_cron, "sequence", "cron");
    case!(sequence_kanban, "sequence", "kanban");
    case!(sequence_child, "sequence", "child");
    case!(epoch_compute, "epoch", "compute");
    case!(epoch_cron, "epoch", "cron");
    case!(epoch_kanban, "epoch", "kanban");
    case!(epoch_child, "epoch", "child");
    case!(generation_compute, "generation", "compute");
    case!(generation_cron, "generation", "cron");
    case!(generation_kanban, "generation", "kanban");
    case!(generation_child, "generation", "child");
    case!(session_compute, "session", "compute");
    case!(session_cron, "session", "cron");
    case!(session_kanban, "session", "kanban");
    case!(session_child, "session", "child");
    case!(payload_compute, "payload", "compute");
    case!(payload_cron, "payload", "cron");
    case!(payload_kanban, "payload", "kanban");
    case!(payload_child, "payload", "child");
}
mod rollback {
    use super::*;
    fn check(stage: &str, mode: &str) {
        let mut db = ready();
        terminal(&db, &root());
        worker(&db, &root(), "terminal");
        db.execute_batch("INSERT INTO system_prompts VALUES('hash','private')")
            .unwrap();
        let old = saved(&db);
        let event = match stage {
            "admission" => "INSERT ON state_meta WHEN NEW.key GLOB 'gateway.terminal_admission.*'",
            "identity" => "INSERT ON state_meta WHEN NEW.key GLOB 'gateway.terminal_identity.*'",
            "worker" => "INSERT ON state_meta WHEN NEW.key GLOB 'gateway.terminal_worker.*'",
            "marker" => "INSERT ON state_meta WHEN NEW.key GLOB 'gateway.retired_session.*'",
            "receipt" => "DELETE ON worker_receipts",
            "routing" => "DELETE ON gateway_routing",
            "session" => "DELETE ON sessions",
            "messages" => "DELETE ON messages",
            "generation" => "INSERT ON conversation_generations",
            _ => "DELETE ON system_prompts",
        };
        db.execute_batch(&format!(
            "CREATE TRIGGER fault BEFORE {event} BEGIN SELECT RAISE({mode},'stop'); END;"
        ))
        .unwrap();
        assert!(remove(&mut db, &root(), false, true).is_err());
        assert!(!retired_session(&db, &root()).unwrap());
        assert_eq!(saved(&db), old);
        assert_eq!(count(&db, "SELECT count(*) FROM sessions"), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM messages"), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM worker_receipts"), 2);
        assert_eq!(count(&db, "SELECT count(*) FROM session_admissions"), 1);
        assert_eq!(
            count(&db, "SELECT count(*) FROM conversation_generations"),
            0
        );
        assert_eq!(count(&db, "SELECT count(*) FROM gateway_routing"), 1);
        assert!(meta(&db, &identity_key("owner", &root(), "req")).is_none());
        assert!(meta(&db, &format!("{RESULT_PREFIX}ad"))
            .unwrap()
            .to_string()
            .contains("private"));
        db.execute_batch("DROP TRIGGER fault").unwrap();
        remove(&mut db, &root(), false, true).unwrap();
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(admission_abort, "admission", "abort");
    case!(admission_rollback, "admission", "rollback");
    case!(identity_abort, "identity", "abort");
    case!(identity_rollback, "identity", "rollback");
    case!(worker_abort, "worker", "abort");
    case!(worker_rollback, "worker", "rollback");
    case!(receipt_abort, "receipt", "abort");
    case!(receipt_rollback, "receipt", "rollback");
    case!(marker_abort, "marker", "abort");
    case!(marker_rollback, "marker", "rollback");
    case!(routing_abort, "routing", "abort");
    case!(routing_rollback, "routing", "rollback");
    case!(session_abort, "session", "abort");
    case!(session_rollback, "session", "rollback");
    case!(messages_abort, "messages", "abort");
    case!(messages_rollback, "messages", "rollback");
    case!(generation_abort, "generation", "abort");
    case!(generation_rollback, "generation", "rollback");
    case!(prompt_abort, "prompt", "abort");
    case!(prompt_rollback, "prompt", "rollback");
}

#[test]
fn invalid_saved_result_rolls_back_before_retirement() {
    for value in ["not-json", "null", "[]"] {
        let mut db = ready();
        terminal(&db, &root());
        db.execute(
            "UPDATE state_meta SET value=? WHERE key=?",
            params![value, format!("{RESULT_PREFIX}ad")],
        )
        .unwrap();
        assert!(remove(&mut db, &root(), false, true).is_err());
        assert!(!retired_session(&db, &root()).unwrap());
        assert_eq!(count(&db, "SELECT count(*) FROM session_admissions"), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM messages"), 1);
    }
}
