#[path = "transfer/queue.rs"]
pub mod fixture;
use fixture::*;

use amateras_agent::gateway::{
    session_contract::{SessionActor, SessionRef},
    session_input_cancel::{CancelTarget, CancelledInputs},
};
fn table() -> CancelledInputs {
    CancelledInputs::new(
        SessionRef {
            session_id: "s".into(),
            profile_id: "work".into(),
        },
        4,
    )
}
fn user() -> SessionActor {
    SessionActor {
        subject: "owner".into(),
        profile_id: "work".into(),
        transport_id: "rpc".into(),
        capabilities: ["session:control".into()].into_iter().collect(),
    }
}
fn cancel(t: &mut CancelledInputs, db: &rusqlite::Connection, p: Value) -> ControlResult {
    t.cancel_target(
        &SQLiteAdmissionRepository::new(db),
        &user(),
        CancelTarget::parse(&p)?,
        |_, _, _| panic!("unexpected stop"),
    )
}
fn input(id: &str) -> Value {
    json!({"session_id":"s","input_id":id})
}
fn batch(i: Value, a: Value) -> Value {
    json!({"session_id":"s","input_ids":i,"admission_ids":a})
}
fn state(db: &rusqlite::Connection, status: &str, outcome: Option<&str>) {
    db.execute(
        "UPDATE session_admissions SET status=?,outcome=?,generation=3 WHERE admission_id='a'",
        rusqlite::params![status, outcome],
    )
    .unwrap();
}

mod tombstones {
    use super::*;
    #[test]
    fn same() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t.before_submit("owner", &input("input-a")).is_some());
    }
    #[test]
    fn replay() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert_eq!(
            t.before_submit("owner", &input("input-a")),
            Some(cancel(&mut t, &db, input("input-a")).unwrap())
        );
    }
    #[test]
    fn other() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t.before_submit("other", &input("input-a")).is_none());
    }
    #[test]
    fn input_key() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t.before_submit("owner", &input("a")).is_none());
    }
    #[test]
    fn session() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit("owner", &json!({"session_id":"other","input_id":"input-a"}))
            .is_none());
    }
    #[test]
    fn no_session() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit("owner", &json!({"input_id":"input-a"}))
            .is_none());
    }
    #[test]
    fn absent() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit("owner", &json!({"session_id":"s"}))
            .is_none());
    }
    #[test]
    fn ticket() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit("owner", &json!({"session_id":"s","admission_id":"input-a"}))
            .is_none());
    }
    #[test]
    fn precedence() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit(
                "owner",
                &json!({"session_id":"s","submission_id":"other","input_id":"input-a"})
            )
            .is_none());
    }
    #[test]
    fn blank() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit("owner", &json!({"session_id":"s","input_id":" input-a "}))
            .is_none());
    }
    #[test]
    fn case_sensitive() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit("owner", &json!({"session_id":"s","input_id":"INPUT-A"}))
            .is_none());
    }
    #[test]
    fn submission() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit(
                "owner",
                &json!({"session_id":"s","submission_id":"input-a"})
            )
            .is_some());
    }
    #[test]
    fn fallback() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit(
                "owner",
                &json!({"session_id":"s","input_id":"input-a","submission_id":null})
            )
            .is_some());
    }
    #[test]
    fn empty_id() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit(
                "owner",
                &json!({"session_id":"s","input_id":"input-a","submission_id":""})
            )
            .is_some());
    }
    #[test]
    fn dual() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t
            .before_submit(
                "owner",
                &json!({"session_id":"s","input_id":"other","submission_id":"input-a"})
            )
            .is_some());
    }
    #[test]
    fn bound() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        for n in 0..256 {
            cancel(&mut t, &db, input(&n.to_string())).unwrap();
        }
        assert!(t.before_submit("owner", &input("input-a")).is_none());
        assert!(t.before_submit("owner", &input("0")).is_some());
    }
    #[test]
    fn refresh() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        for n in 0..255 {
            cancel(&mut t, &db, input(&n.to_string())).unwrap();
        }
        cancel(&mut t, &db, input("input-a")).unwrap();
        cancel(&mut t, &db, input("last")).unwrap();
        assert!(t.before_submit("owner", &input("input-a")).is_some());
        assert!(t.before_submit("owner", &input("0")).is_none());
    }
    #[test]
    fn admission_id() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert_eq!(
            t.before_submit("owner", &input("input-a")).unwrap()["admission_id"],
            json!("")
        );
    }
    #[test]
    fn sequence() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert_eq!(
            t.before_submit("owner", &input("input-a")).unwrap()["sequence"],
            json!(0)
        );
    }
    #[test]
    fn status() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert_eq!(
            t.before_submit("owner", &input("input-a")).unwrap()["status"],
            json!("terminal")
        );
    }
    #[test]
    fn outcome() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert_eq!(
            t.before_submit("owner", &input("input-a")).unwrap()["outcome"],
            json!("cancelled")
        );
    }
    #[test]
    fn authority_epoch() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert_eq!(
            t.before_submit("owner", &input("input-a")).unwrap()["authority_epoch"],
            json!(4)
        );
    }
    #[test]
    fn execution_generation() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert_eq!(
            t.before_submit("owner", &input("input-a")).unwrap()["execution_generation"],
            json!(null)
        );
    }
    #[test]
    fn reference() {
        let db = database();
        let mut t = table();
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert_eq!(
            t.before_submit("owner", &input("input-a")).unwrap()["ref"],
            json!({"profile_id":"work","session_id":"s"})
        );
    }
}

mod ticket {
    use super::*;
    #[test]
    fn input_key() {
        let db = database();
        let mut t = table();
        original(&db);
        assert_eq!(
            cancel(&mut t, &db, input("input-a")).unwrap()["admission_id"],
            "a"
        );
    }
    #[test]
    fn retry() {
        let db = database();
        let mut t = table();
        original(&db);
        assert_eq!(
            cancel(&mut t, &db, input("input-a")).unwrap(),
            cancel(&mut t, &db, target()).unwrap()
        );
    }
    #[test]
    fn durable() {
        let db = database();
        let mut t = table();
        original(&db);
        cancel(&mut t, &db, target()).unwrap();
        assert_eq!(row(&db, "a").outcome.as_deref(), Some("cancelled"));
    }
    #[test]
    fn no_marker() {
        let db = database();
        let mut t = table();
        original(&db);
        cancel(&mut t, &db, input("input-a")).unwrap();
        assert!(t.before_submit("owner", &input("input-a")).is_none());
    }
    #[test]
    fn missing() {
        let db = database();
        let mut t = table();
        original(&db);
        reject(
            cancel(&mut t, &db, json!({"session_id":"s","admission_id":"b"})),
            "not_found",
        );
        assert_queued(&db);
    }
    #[test]
    fn unknown() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "unknown", None);
        reject(cancel(&mut t, &db, target()), "unknown_execution");
    }
    #[test]
    fn steering() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("steering"));
        reject(cancel(&mut t, &db, target()), "stale_generation");
    }
    #[test]
    fn readonly() {
        let db = database();
        let mut t = table();
        original(&db);
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        reject(cancel(&mut t, &db, target()), "storage_unavailable");
        assert_queued(&db);
    }
    #[test]
    fn stale() {
        let db = database();
        let mut t = table();
        original(&db);
        db.execute("UPDATE runtime_epoch SET epoch=5", []).unwrap();
        reject(cancel(&mut t, &db, target()), "stale_epoch");
        assert_queued(&db);
    }
    #[test]
    fn owner() {
        let db = database();
        let mut t = table();
        original(&db);
        db.execute("UPDATE session_admissions SET principal_id='other'", [])
            .unwrap();
        reject(cancel(&mut t, &db, target()), "permission_denied");
        assert_queued(&db);
    }
    #[test]
    fn session() {
        let db = database();
        let mut t = table();
        original(&db);
        db.execute(
            "UPDATE session_admissions SET target_session_id='other'",
            [],
        )
        .unwrap();
        reject(cancel(&mut t, &db, target()), "permission_denied");
        assert_queued(&db);
    }
    #[test]
    fn cancelled() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("cancelled"));
        assert_eq!(
            cancel(&mut t, &db, target()).unwrap()["outcome"],
            "cancelled"
        );
    }
    #[test]
    fn interrupted() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("interrupted"));
        assert_eq!(
            cancel(&mut t, &db, target()).unwrap()["outcome"],
            "interrupted"
        );
    }
    #[test]
    fn completed() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("completed"));
        assert_eq!(
            cancel(&mut t, &db, target()).unwrap()["outcome"],
            "completed"
        );
    }
    #[test]
    fn failed() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("failed"));
        assert_eq!(cancel(&mut t, &db, target()).unwrap()["outcome"], "failed");
    }
    #[test]
    fn steered() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("steered"));
        assert_eq!(cancel(&mut t, &db, target()).unwrap()["outcome"], "steered");
    }
}

mod existing {
    use super::*;
    #[test]
    fn cancelled() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("cancelled"));
        let r = cancel(&mut t, &db, batch(json!(["input-a"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-a"]));
        assert_eq!(r["terminal_input_ids"], json!(["input-a"]));
    }
    #[test]
    fn interrupted() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("interrupted"));
        let r = cancel(&mut t, &db, batch(json!(["input-a"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-a"]));
        assert_eq!(r["terminal_input_ids"], json!(["input-a"]));
    }
    #[test]
    fn completed() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("completed"));
        let r = cancel(&mut t, &db, batch(json!(["input-a"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!([]));
        assert_eq!(r["terminal_input_ids"], json!(["input-a"]));
    }
    #[test]
    fn failed() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("failed"));
        let r = cancel(&mut t, &db, batch(json!(["input-a"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!([]));
        assert_eq!(r["terminal_input_ids"], json!(["input-a"]));
    }
    #[test]
    fn steered() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("steered"));
        let r = cancel(&mut t, &db, batch(json!(["input-a"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!([]));
        assert_eq!(r["terminal_input_ids"], json!(["input-a"]));
    }
    #[test]
    fn steering() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "terminal", Some("steering"));
        let r = cancel(&mut t, &db, batch(json!(["input-a"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!([]));
        assert_eq!(r["terminal_input_ids"], json!(["input-a"]));
    }
    #[test]
    fn unknown() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "unknown", None);
        let r = cancel(&mut t, &db, batch(json!(["input-a"]), json!([]))).unwrap();
        assert_eq!(r["terminal_input_ids"], json!([]));
        assert_eq!(row(&db, "a").status, AdmissionStatus::Unknown);
    }
    #[test]
    fn stale_owner() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        db.execute("UPDATE session_admissions SET owner_epoch=2", [])
            .unwrap();
        assert_eq!(
            cancel(&mut t, &db, batch(json!(["input-a"]), json!([]))).unwrap()
                ["terminal_input_ids"],
            json!([])
        );
    }
    #[test]
    fn validate_first() {
        let db = database();
        let mut t = table();
        original(&db);
        put(&db, "x", "x", "s", "other", json!({}));
        reject(
            cancel(
                &mut t,
                &db,
                batch(json!(["missing", "input-a"]), json!(["x"])),
            ),
            "permission_denied",
        );
        assert!(t.before_submit("owner", &input("missing")).is_none());
        assert_queued(&db);
    }
}

mod batching {
    use super::*;
    #[test]
    fn first() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["input-a"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-a"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn second() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["input-b"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-b"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Queued);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn both() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["input-a", "input-b"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-a", "input-b"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn reverse() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["input-b", "input-a"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-b", "input-a"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn dedup() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["input-a", "input-a"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-a"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn same() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["input-a"]), json!(["a"]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-a"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn overlap() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["input-b"]), json!(["a", "b"]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-b"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn ticket() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!([]), json!(["a"]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!([]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn tickets() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!([]), json!(["b", "a"]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!([]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn absent() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!([]), json!(["c"]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!([]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Queued);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn missing() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["x"]), json!([]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["x"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Queued);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn mixed() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(
            &mut t,
            &db,
            batch(json!(["x", "input-b", "input-a"]), json!(["z"])),
        )
        .unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["x", "input-b", "input-a"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn missing_first() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(
            &mut t,
            &db,
            batch(json!(["input-a", "x", "input-b", "y"]), json!([])),
        )
        .unwrap();
        assert_eq!(
            r["cancelled_input_ids"],
            json!(["x", "y", "input-a", "input-b"])
        );
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn duplicated() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(
            &mut t,
            &db,
            batch(
                json!(["x", "input-a", "x", "input-b"]),
                json!(["a", "b", "b"]),
            ),
        )
        .unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["x", "input-a", "input-b"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn distinct() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["a", "b"]), json!(["a", "b"]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["a", "b"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn case_sensitive() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["input-A"]), json!(["B"]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["input-A"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Queued);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn spaces() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!([" x "]), json!([" b "]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!([" x "]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Queued);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn unicode() {
        let db = database();
        let mut t = table();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let r = cancel(&mut t, &db, batch(json!(["質問"]), json!(["a"]))).unwrap();
        assert_eq!(r["cancelled_input_ids"], json!(["質問"]));
        assert_eq!(r["terminal_input_ids"], r["cancelled_input_ids"]);
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
}

mod authorization {
    use super::*;
    #[test]
    fn subject() {
        let db = database();
        let mut t = table();
        original(&db);
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut actor = user();
        let which = CancelTarget::Admission("a".into());
        actor.subject.clear();
        reject(
            t.cancel_target(&repo, &actor, which, |_, _, _| panic!()),
            "permission_denied",
        );
        assert_queued(&db);
    }
    #[test]
    fn transport() {
        let db = database();
        let mut t = table();
        original(&db);
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut actor = user();
        let which = CancelTarget::Admission("a".into());
        actor.transport_id.clear();
        reject(
            t.cancel_target(&repo, &actor, which, |_, _, _| panic!()),
            "permission_denied",
        );
        assert_queued(&db);
    }
    #[test]
    fn profile() {
        let db = database();
        let mut t = table();
        original(&db);
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut actor = user();
        let which = CancelTarget::Admission("a".into());
        actor.profile_id.clear();
        reject(
            t.cancel_target(&repo, &actor, which, |_, _, _| panic!()),
            "profile_mismatch",
        );
        assert_queued(&db);
    }
    #[test]
    fn viewer() {
        let db = database();
        let mut t = table();
        original(&db);
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut actor = user();
        let which = CancelTarget::Admission("a".into());
        actor.capabilities.clear();
        reject(
            t.cancel_target(&repo, &actor, which, |_, _, _| panic!()),
            "permission_denied",
        );
        assert_queued(&db);
    }
    #[test]
    fn other() {
        let db = database();
        let mut t = table();
        original(&db);
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut actor = user();
        let which = CancelTarget::Admission("a".into());
        actor.subject = "other".into();
        reject(
            t.cancel_target(&repo, &actor, which, |_, _, _| panic!()),
            "permission_denied",
        );
        assert_queued(&db);
    }
    #[test]
    fn read() {
        let db = database();
        let mut t = table();
        original(&db);
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut actor = user();
        let which = CancelTarget::Admission("a".into());
        actor.capabilities = ["session:read".into()].into_iter().collect();
        reject(
            t.cancel_target(&repo, &actor, which, |_, _, _| panic!()),
            "permission_denied",
        );
        assert_queued(&db);
    }
    #[test]
    fn submit() {
        let db = database();
        let mut t = table();
        original(&db);
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut actor = user();
        let which = CancelTarget::Admission("a".into());
        actor.capabilities = ["session:submit".into()].into_iter().collect();
        reject(
            t.cancel_target(&repo, &actor, which, |_, _, _| panic!()),
            "permission_denied",
        );
        assert_queued(&db);
    }
}

mod single {
    use super::*;
    #[test]
    fn stop() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&target()).unwrap();
        let mut calls = 0;
        t.cancel_target(&repo, &user(), which, |r, e, g| {
            assert_eq!((r.session_id.as_str(), e, g), ("s", 4, 3));
            calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 1);
    }
    #[test]
    fn settled() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&target()).unwrap();
        t.cancel_target(&repo, &user(), which, |_, _, _| {
            state(&db, "terminal", Some("interrupted"));
            Ok(())
        })
        .unwrap();
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn stale() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&target()).unwrap();
        t.cancel_target(&repo, &user(), which, |_, _, _| {
            Err(AuthorityRefusal::new("stale_generation"))
        })
        .unwrap();
        assert_eq!(row(&db, "a").status, AdmissionStatus::Started);
    }
    #[test]
    fn error() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&target()).unwrap();
        reject(
            t.cancel_target(&repo, &user(), which, |_, _, _| {
                Err(AuthorityRefusal::new("busy"))
            }),
            "busy",
        );
    }
    #[test]
    fn prior_owner() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&target()).unwrap();
        db.execute("UPDATE session_admissions SET owner_epoch=1", [])
            .unwrap();
        reject(
            t.cancel_target(&repo, &user(), which, |_, _, _| panic!()),
            "stale_generation",
        );
    }
}

mod by_input {
    use super::*;
    #[test]
    fn stop() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&input("input-a")).unwrap();
        let mut calls = 0;
        t.cancel_target(&repo, &user(), which, |r, e, g| {
            assert_eq!((r.session_id.as_str(), e, g), ("s", 4, 3));
            calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 1);
    }
    #[test]
    fn settled() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&input("input-a")).unwrap();
        t.cancel_target(&repo, &user(), which, |_, _, _| {
            state(&db, "terminal", Some("interrupted"));
            Ok(())
        })
        .unwrap();
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn stale() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&input("input-a")).unwrap();
        t.cancel_target(&repo, &user(), which, |_, _, _| {
            Err(AuthorityRefusal::new("stale_generation"))
        })
        .unwrap();
        assert_eq!(row(&db, "a").status, AdmissionStatus::Started);
    }
    #[test]
    fn error() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&input("input-a")).unwrap();
        reject(
            t.cancel_target(&repo, &user(), which, |_, _, _| {
                Err(AuthorityRefusal::new("busy"))
            }),
            "busy",
        );
    }
    #[test]
    fn prior_owner() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&input("input-a")).unwrap();
        db.execute("UPDATE session_admissions SET owner_epoch=1", [])
            .unwrap();
        reject(
            t.cancel_target(&repo, &user(), which, |_, _, _| panic!()),
            "stale_generation",
        );
    }
}

mod many {
    use super::*;
    #[test]
    fn stop() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&batch(json!(["input-a"]), json!(["a"]))).unwrap();
        let mut calls = 0;
        t.cancel_target(&repo, &user(), which, |r, e, g| {
            assert_eq!((r.session_id.as_str(), e, g), ("s", 4, 3));
            calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 1);
    }
    #[test]
    fn settled() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&batch(json!(["input-a"]), json!(["a"]))).unwrap();
        t.cancel_target(&repo, &user(), which, |_, _, _| {
            state(&db, "terminal", Some("interrupted"));
            Ok(())
        })
        .unwrap();
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn stale() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&batch(json!(["input-a"]), json!(["a"]))).unwrap();
        t.cancel_target(&repo, &user(), which, |_, _, _| {
            Err(AuthorityRefusal::new("stale_generation"))
        })
        .unwrap();
        assert_eq!(row(&db, "a").status, AdmissionStatus::Started);
    }
    #[test]
    fn error() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&batch(json!(["input-a"]), json!(["a"]))).unwrap();
        reject(
            t.cancel_target(&repo, &user(), which, |_, _, _| {
                Err(AuthorityRefusal::new("busy"))
            }),
            "busy",
        );
    }
    #[test]
    fn prior_owner() {
        let db = database();
        let mut t = table();
        original(&db);
        state(&db, "started", None);
        let repo = SQLiteAdmissionRepository::new(&db);
        let which = CancelTarget::parse(&batch(json!(["input-a"]), json!(["a"]))).unwrap();
        db.execute("UPDATE session_admissions SET owner_epoch=1", [])
            .unwrap();
        t.cancel_target(&repo, &user(), which, |_, _, _| panic!())
            .unwrap();
    }
}
