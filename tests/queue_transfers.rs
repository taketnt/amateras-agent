#[path = "transfer/queue.rs"]
pub mod fixture;
use fixture::*;
fn set(db: &rusqlite::Connection, status: &str, outcome: Option<&str>) {
    db.execute(
        "UPDATE session_admissions SET status=?1,outcome=?2,generation=CASE WHEN ?1='started' THEN 3 ELSE generation END WHERE admission_id='a'",
        rusqlite::params![status, outcome],
    )
    .unwrap();
}
fn fail_update(db: &rusqlite::Connection) {
    db.execute_batch("CREATE TRIGGER fail BEFORE UPDATE ON session_admissions BEGIN SELECT RAISE(ABORT,'write');END;").unwrap();
}

mod delivery {
    use super::*;
    #[test]
    fn arguments() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |sid, g, id, t| {
            assert_eq!((sid, g, id, t), ("s", 3, "a", "first"));
            assert_eq!(row(&db, id).outcome.as_deref(), Some("steering"));
            Ok(true)
        })
        .unwrap();
    }
    #[test]
    fn confirmed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        assert!(matches!(transfers["a"], Transfer::Confirmed(true)));
    }
    #[test]
    fn generation() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        assert_eq!(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
                .unwrap()
                .generation,
            Some(3)
        );
    }
    #[test]
    fn replay() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!())
            .unwrap();
        assert_eq!(transfers.len(), 1);
    }
    #[test]
    fn restart() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        transfers.clear();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!())
            .unwrap();
        assert!(transfers.is_empty());
    }
    #[test]
    fn settled() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        set(&db, "terminal", Some("steered"));
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!())
            .unwrap();
        assert!(transfers.is_empty());
    }
    #[test]
    fn unavailable() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(false)),
            "steer_unavailable",
        );
        assert!(transfers.is_empty());
        assert_queued(&db);
    }
    #[test]
    fn retry() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(false)),
            "steer_unavailable",
        );
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        assert_eq!(transfers.len(), 1);
    }
    #[test]
    fn failure() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| {
                Err(AuthorityRefusal::new("lost"))
            }),
            "lost",
        );
        assert!(matches!(
            transfers["a"],
            Transfer::Evidence(SteerEvidence::Unknown)
        ));
    }
    #[test]
    fn lost_replay() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| {
                Err(AuthorityRefusal::new("lost"))
            }),
            "lost",
        );
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!())
            .unwrap();
        assert_eq!(row(&db, "a").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn rollback_failed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| {
                fail_update(&db);
                Ok(false)
            }),
            "storage_unavailable",
        );
        assert!(transfers.contains_key("a"));
    }
    #[test]
    fn race() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| {
                set(&db, "terminal", Some("steered"));
                Ok(false)
            }),
            "unknown_execution",
        );
        assert!(transfers.contains_key("a"));
    }
    #[test]
    fn write() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        fail_update(&db);
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "storage_unavailable",
        );
        assert!(transfers.is_empty());
        assert_queued(&db);
    }
    #[test]
    fn zero() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 0, &mut transfers, |_, _, _, _| panic!()),
            "stale_generation",
        );
        assert_queued(&db);
    }
    #[test]
    fn negative() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), -1, &mut transfers, |_, _, _, _| panic!()),
            "stale_generation",
        );
        assert_queued(&db);
    }
    #[test]
    fn older() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 2, &mut transfers, |_, _, _, _| panic!()),
            "session_idle",
        );
        assert_queued(&db);
    }
    #[test]
    fn later() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 4, &mut transfers, |_, _, _, _| panic!()),
            "session_idle",
        );
        assert_queued(&db);
    }
    #[test]
    fn max() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(
                &a,
                &target(),
                9223372036854775000,
                &mut transfers,
                |_, _, _, _| panic!(),
            ),
            "session_idle",
        );
        assert_queued(&db);
    }
}

mod duplicates {
    use super::*;
    #[test]
    fn confirmed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        transfers.insert("a".into(), Transfer::Confirmed(true));
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "stale_generation",
        );
        assert_queued(&db);
    }
    #[test]
    fn refused() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        transfers.insert("a".into(), Transfer::Confirmed(false));
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "stale_generation",
        );
        assert_queued(&db);
    }
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        transfers.insert("a".into(), Transfer::Evidence(SteerEvidence::Unknown));
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "stale_generation",
        );
        assert_queued(&db);
    }
    #[test]
    fn consumed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        transfers.insert("a".into(), Transfer::Evidence(SteerEvidence::Consumed));
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "stale_generation",
        );
        assert_queued(&db);
    }
    #[test]
    fn unsettled() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        transfers.insert(
            "a".into(),
            Transfer::Evidence(SteerEvidence::NeedsConfirmation),
        );
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "stale_generation",
        );
        assert_queued(&db);
    }
}

mod projection {
    use super::*;
    #[test]
    fn status() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["status"], json!("started"));
    }
    #[test]
    fn outcome() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["outcome"], json!(null));
    }
    #[test]
    fn steering() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["steering"], json!(true));
    }
    #[test]
    fn controls() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["controls"], json!([]));
    }
    #[test]
    fn input_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["input_id"], json!("input-a"));
    }
    #[test]
    fn text() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["text"], json!("first"));
    }
    #[test]
    fn execution_generation() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["execution_generation"], json!(3));
    }
    #[test]
    fn authority_epoch() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["authority_epoch"], json!(4));
    }
    #[test]
    fn automation() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["automation"], json!(false));
    }
    #[test]
    fn sequence() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["sequence"], json!(1));
    }
    #[test]
    fn reference() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let list = q.pending(&a, &target(), &transfers).unwrap();
        let r = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["admission_id"] == "a")
            .unwrap();
        assert_eq!(r["ref"], json!({"profile_id":"work","session_id":"s"}));
    }
}

mod receipt_view {
    use super::*;
    #[test]
    fn text() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert!(r.get("text").is_none());
    }
    #[test]
    fn input_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert!(r.get("input_id").is_none());
    }
    #[test]
    fn steering() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert!(r.get("steering").is_none());
    }
    #[test]
    fn controls() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert!(r.get("controls").is_none());
    }
    #[test]
    fn payload() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert!(r.get("payload").is_none());
    }
    #[test]
    fn principal_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert!(r.get("principal_id").is_none());
    }
    #[test]
    fn request_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert!(r.get("request_id").is_none());
    }
    #[test]
    fn automation() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert!(r.get("automation").is_none());
    }
    #[test]
    fn status() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert_eq!(r["status"], "started");
    }
    #[test]
    fn hidden() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        running(&db);
        let mut transfers = SteerTransfers::new();
        q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| Ok(true))
            .unwrap();
        let r = q.receipt(&a, &target()).unwrap();
        assert!(r["outcome"].is_null());
    }
}

mod order {
    use super::*;
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        reject(q.send_queued_next(&a, &target()), "not_found");
    }
    #[test]
    fn other() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        put(&db, "a", "a", "other", "owner", json!({"text":"a"}));
        reject(q.send_queued_next(&a, &target()), "permission_denied");
    }
    #[test]
    fn stranger() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        put(&db, "a", "a", "s", "stranger", json!({"text":"a"}));
        reject(q.send_queued_next(&a, &target()), "permission_denied");
    }
    #[test]
    fn null_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!(null);
        reject(q.send_queued_next(&a, &p), "invalid_params");
    }
    #[test]
    fn empty() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!("");
        reject(q.send_queued_next(&a, &p), "invalid_params");
    }
    #[test]
    fn spaces() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!("  ");
        reject(q.send_queued_next(&a, &p), "invalid_params");
    }
    #[test]
    fn boolean() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!(true);
        reject(q.send_queued_next(&a, &p), "invalid_params");
    }
    #[test]
    fn array() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!([]);
        reject(q.send_queued_next(&a, &p), "invalid_params");
    }
    #[test]
    fn object() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!({});
        reject(q.send_queued_next(&a, &p), "invalid_params");
    }
    #[test]
    fn number() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!(12);
        reject(q.send_queued_next(&a, &p), "invalid_params");
    }
}

mod read {
    use super::*;
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        reject(q.receipt(&a, &target()), "not_found");
    }
    #[test]
    fn other() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        put(&db, "a", "a", "other", "owner", json!({"text":"a"}));
        reject(q.receipt(&a, &target()), "permission_denied");
    }
    #[test]
    fn stranger() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        put(&db, "a", "a", "s", "stranger", json!({"text":"a"}));
        reject(q.receipt(&a, &target()), "permission_denied");
    }
    #[test]
    fn null_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!(null);
        reject(q.receipt(&a, &p), "invalid_params");
    }
    #[test]
    fn empty() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!("");
        reject(q.receipt(&a, &p), "invalid_params");
    }
    #[test]
    fn spaces() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!("  ");
        reject(q.receipt(&a, &p), "invalid_params");
    }
    #[test]
    fn boolean() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!(true);
        reject(q.receipt(&a, &p), "invalid_params");
    }
    #[test]
    fn array() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!([]);
        reject(q.receipt(&a, &p), "invalid_params");
    }
    #[test]
    fn object() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!({});
        reject(q.receipt(&a, &p), "invalid_params");
    }
    #[test]
    fn number() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut p = target();
        p["admission_id"] = json!(12);
        reject(q.receipt(&a, &p), "invalid_params");
    }
}

mod deliver {
    use super::*;
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "not_found",
        );
    }
    #[test]
    fn other() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        put(&db, "a", "a", "other", "owner", json!({"text":"a"}));
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "permission_denied",
        );
    }
    #[test]
    fn stranger() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        put(&db, "a", "a", "s", "stranger", json!({"text":"a"}));
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "permission_denied",
        );
    }
    #[test]
    fn null_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        let mut p = target();
        p["admission_id"] = json!(null);
        reject(
            q.steer_queued(&a, &p, 3, &mut transfers, |_, _, _, _| panic!()),
            "invalid_params",
        );
    }
    #[test]
    fn empty() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        let mut p = target();
        p["admission_id"] = json!("");
        reject(
            q.steer_queued(&a, &p, 3, &mut transfers, |_, _, _, _| panic!()),
            "invalid_params",
        );
    }
    #[test]
    fn spaces() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        let mut p = target();
        p["admission_id"] = json!("  ");
        reject(
            q.steer_queued(&a, &p, 3, &mut transfers, |_, _, _, _| panic!()),
            "invalid_params",
        );
    }
    #[test]
    fn boolean() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        let mut p = target();
        p["admission_id"] = json!(true);
        reject(
            q.steer_queued(&a, &p, 3, &mut transfers, |_, _, _, _| panic!()),
            "invalid_params",
        );
    }
    #[test]
    fn array() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        let mut p = target();
        p["admission_id"] = json!([]);
        reject(
            q.steer_queued(&a, &p, 3, &mut transfers, |_, _, _, _| panic!()),
            "invalid_params",
        );
    }
    #[test]
    fn object() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        let mut p = target();
        p["admission_id"] = json!({});
        reject(
            q.steer_queued(&a, &p, 3, &mut transfers, |_, _, _, _| panic!()),
            "invalid_params",
        );
    }
    #[test]
    fn number() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        let mut transfers = SteerTransfers::new();
        let mut p = target();
        p["admission_id"] = json!(12);
        reject(
            q.steer_queued(&a, &p, 3, &mut transfers, |_, _, _, _| panic!()),
            "invalid_params",
        );
    }
}

mod priority {
    use super::*;
    #[test]
    fn gate() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let stop = stopped();
        let mut q = q;
        q.gate = AdmissionGate::Refuse(&stop);
        reject(q.send_queued_next(&a, &target()), "runtime_draining");
        assert_queued(&db);
    }
    #[test]
    fn stale() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut q = q;
        q.epoch = 2;
        reject(q.send_queued_next(&a, &target()), "stale_epoch");
        assert_queued(&db);
    }
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        set(&db, "unknown", None);
        reject(q.send_queued_next(&a, &target()), "admission_started");
    }
    #[test]
    fn interrupted() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        set(&db, "terminal", Some("interrupted"));
        reject(q.send_queued_next(&a, &target()), "admission_started");
    }
}

mod transfer {
    use super::*;
    #[test]
    fn gate() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut transfers = SteerTransfers::new();
        let stop = stopped();
        let mut q = q;
        q.gate = AdmissionGate::Refuse(&stop);
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "runtime_draining",
        );
        assert_queued(&db);
    }
    #[test]
    fn stale() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut transfers = SteerTransfers::new();
        let mut q = q;
        q.epoch = 2;
        running(&db);
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "stale_epoch",
        );
        assert_queued(&db);
    }
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut transfers = SteerTransfers::new();
        set(&db, "unknown", None);
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "admission_started",
        );
    }
    #[test]
    fn interrupted() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut transfers = SteerTransfers::new();
        set(&db, "terminal", Some("interrupted"));
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "admission_started",
        );
    }
    #[test]
    fn started() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut transfers = SteerTransfers::new();
        set(&db, "started", None);
        reject(
            q.steer_queued(&a, &target(), 3, &mut transfers, |_, _, _, _| panic!()),
            "admission_started",
        );
    }
}

mod release {
    use super::*;
    #[test]
    fn gate() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let stop = stopped();
        let mut q = q;
        q.gate = AdmissionGate::Refuse(&stop);
        reject(q.resume_queue(&a, &target()), "runtime_draining");
        assert_queued(&db);
    }
    #[test]
    fn stale() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut q = q;
        q.epoch = 2;
        reject(q.resume_queue(&a, &target()), "stale_epoch");
        assert_queued(&db);
    }
}

mod resume {
    use super::*;
    #[test]
    fn empty() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        assert!(!q.resume_queue(&a, &target()).unwrap());
    }
    #[test]
    fn held() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        hold(&db);
        assert!(q.resume_queue(&a, &target()).unwrap());
    }
    #[test]
    fn twice() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        hold(&db);
        q.resume_queue(&a, &target()).unwrap();
        assert!(!q.resume_queue(&a, &target()).unwrap());
    }
    #[test]
    fn separate() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        hold(&db);
        assert!(!q.resume_queue(&a, &json!({"session_id":"other"})).unwrap());
        assert!(q.resume_queue(&a, &target()).unwrap());
    }
    #[test]
    fn after_priority() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        hold(&db);
        assert!(!q.send_queued_next(&a, &target()).unwrap().1);
        assert!(!q.resume_queue(&a, &target()).unwrap());
    }
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        hold(&db);
        add(&db, "lost", json!({}));
        db.execute(
            "UPDATE session_admissions SET status='unknown' WHERE admission_id='lost'",
            [],
        )
        .unwrap();
        assert!(q.send_queued_next(&a, &target()).unwrap().1);
        assert!(q.resume_queue(&a, &target()).unwrap());
    }
    #[test]
    fn readonly() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        hold(&db);
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        reject(q.resume_queue(&a, &target()), "storage_unavailable");
    }
}

mod sorting {
    use super::*;
    #[test]
    fn fifo() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(list(), ["a", "b", "c"]);
    }
    #[test]
    fn first() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"a"}))
            .unwrap();
        assert_eq!(list(), ["a", "b", "c"]);
    }
    #[test]
    fn middle() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        assert_eq!(list(), ["b", "a", "c"]);
    }
    #[test]
    fn last() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"c"}))
            .unwrap();
        assert_eq!(list(), ["c", "a", "b"]);
    }
    #[test]
    fn again() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        assert_eq!(list(), ["b", "a", "c"]);
    }
    #[test]
    fn two() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"c"}))
            .unwrap();
        assert_eq!(list(), ["c", "b", "a"]);
    }
    #[test]
    fn three() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"c"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"a"}))
            .unwrap();
        assert_eq!(list(), ["a", "b", "c"]);
    }
    #[test]
    fn reverse() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"a"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"c"}))
            .unwrap();
        assert_eq!(list(), ["c", "b", "a"]);
    }
    #[test]
    fn promote() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"c"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        assert_eq!(list(), ["b", "c", "a"]);
    }
    #[test]
    fn cycle() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"a"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"c"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"a"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        assert_eq!(list(), ["b", "a", "c"]);
    }
    #[test]
    fn active_last() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        running(&db);
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"c"}))
            .unwrap();
        assert_eq!(list(), ["live", "c", "a", "b"]);
    }
    #[test]
    fn active() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        running(&db);
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"b"}))
            .unwrap();
        q.send_queued_next(&a, &json!({"session_id":"s","admission_id":"a"}))
            .unwrap();
        assert_eq!(list(), ["live", "a", "b", "c"]);
    }
    #[test]
    fn write() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        fail_update(&db);
        reject(q.send_queued_next(&a, &target()), "storage_unavailable");
        assert_eq!(list(), ["a", "b", "c"]);
    }
    #[test]
    fn started() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        set(&db, "started", None);
        assert_eq!(
            q.send_queued_next(&a, &target()).unwrap().0.status,
            AdmissionStatus::Started
        );
        assert_eq!(list()[0], "a");
    }
    #[test]
    fn viewer() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(list().len(), 3);
        let mut q = q;
        q.viewer_input = &|_| false;
        reject(q.send_queued_next(&a, &target()), "unsupported_control");
    }
    #[test]
    fn other() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        add(&db, "c", json!({"text":"third"}));
        let list = || {
            q.pending_rows(&a, &target(), &SteerTransfers::new())
                .unwrap()
                .into_iter()
                .map(|r| r.admission_id)
                .collect::<Vec<_>>()
        };
        put(&db, "d", "d", "other", "owner", json!({}));
        assert_eq!(list().len(), 3);
    }
}
