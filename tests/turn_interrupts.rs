#[path = "transfer/queue.rs"]
pub mod fixture;
use fixture::*;

use amateras_agent::gateway::{
    session_contract::{SessionActor, SessionRef},
    session_queue_hold::{QueueHold, StopCandidates},
};
fn stop(repo: &impl AdmissionRepository, hold: &mut QueueHold) -> bool {
    StopCandidates::read(repo, "s", 4, 3, &SteerTransfers::new())
        .unwrap()
        .arm(hold, repo)
        .unwrap()
}
fn release(repo: &impl AdmissionRepository, h: &mut QueueHold, n: u64) -> bool {
    h.resume_queue(
        repo,
        4,
        &SessionActor {
            subject: "owner".into(),
            profile_id: "work".into(),
            transport_id: "socket".into(),
            capabilities: ["session:control".into()].into_iter().collect(),
        },
        &SessionRef {
            session_id: "s".into(),
            profile_id: "work".into(),
        },
        n,
    )
    .unwrap()
}
fn mark(
    db: &rusqlite::Connection,
    id: &str,
    status: &str,
    g: i64,
    epoch: i64,
    outcome: Option<&str>,
) {
    db.execute("UPDATE session_admissions SET status=?,generation=?,owner_epoch=?,outcome=? WHERE admission_id=?",rusqlite::params![status,g,epoch,outcome,id]).unwrap();
}
fn transfer() -> SteerTransfers {
    let mut t = SteerTransfers::new();
    t.insert("a".into(), Transfer::Confirmed(true));
    t
}

mod invalid {
    use super::*;
    #[test]
    fn empty() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        assert!(StopCandidates::read(&repo, "", 4, 3, &transfer()).is_err());
    }
    #[test]
    fn blank() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        assert!(StopCandidates::read(&repo, " ", 4, 3, &transfer()).is_err());
    }
    #[test]
    fn zero() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        assert!(StopCandidates::read(&repo, "s", 4, 0, &transfer()).is_err());
    }
    #[test]
    fn negative() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        assert!(StopCandidates::read(&repo, "s", 4, -1, &transfer()).is_err());
    }
    #[test]
    fn epoch() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        assert!(StopCandidates::read(&repo, "s", 0, 1, &transfer()).is_err());
    }
    #[test]
    fn old_epoch() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        assert!(StopCandidates::read(&repo, "s", -1, 1, &transfer()).is_err());
    }
}

mod initial {
    use super::*;
    #[test]
    fn empty() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        assert!(!stop(&repo, &mut h));
        assert_eq!(h.stops(), 0);
    }
    #[test]
    fn missing_ticket() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
    }
    #[test]
    fn live() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        running(&db);
        assert!(!stop(&repo, &mut h));
    }
    #[test]
    fn other() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        put(&db, "a", "input-a", "other", "owner", json!({}));
        assert!(!stop(&repo, &mut h));
    }
    #[test]
    fn arriving() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        h.in_flight("new", "owner").unwrap();
        assert!(stop(&repo, &mut h));
        assert!(h.is_held("new"));
    }
    #[test]
    fn replacement() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        h.reserve("new", "owner", Some("old".into())).unwrap();
        assert!(!stop(&repo, &mut h));
    }
    #[test]
    fn empty_then_new() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        assert!(!stop(&repo, &mut h));
        original(&db);
        assert!(!h.queue_held(&repo.list("s", true).unwrap()));
    }
    #[test]
    fn none_to_release() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        assert!(!release(&repo, &mut h, 0));
    }
    #[test]
    fn irrelevant() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        h.inherit_stored("old", true);
        assert!(!stop(&repo, &mut h));
        assert_eq!(h.stops(), 0);
    }
}

mod durable {
    use super::*;
    #[test]
    fn stored_key() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        assert!(repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn not_ticket() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        assert!(!repo.queue_hold("s").unwrap().contains("a"));
    }
    #[test]
    fn lookup() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        assert!(h.is_held("input-a"));
    }
    #[test]
    fn ordered() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        assert!(h.queue_held(&repo.list("s", true).unwrap()));
    }
    #[test]
    fn restart() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        let mut next = QueueHold::default();
        next.restore(&repo, "s").unwrap();
        assert!(next.is_held("input-a"));
    }
    #[test]
    fn head() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        let mut next = QueueHold::default();
        assert!(next
            .drain_holds_head(&repo, "s", Some(&row(&db, "a")))
            .unwrap());
    }
    #[test]
    fn later() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        add(&db, "b", json!({}));
        assert!(!h.is_held("input-b"));
    }
    #[test]
    fn replacement() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        h.reserve("new", "owner", Some("input-a".into())).unwrap();
        assert!(h.is_held("new"));
    }
    #[test]
    fn wrong_key() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        h.reserve("new", "owner", Some("input-b".into())).unwrap();
        assert!(!h.is_held("new"));
    }
    #[test]
    fn released() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        assert!(release(&repo, &mut h, 1));
        assert!(!h.is_held("input-a"));
        assert!(repo.queue_hold("s").unwrap().is_empty());
    }
    #[test]
    fn twice() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        assert!(release(&repo, &mut h, 1));
        assert!(!release(&repo, &mut h, 1));
    }
    #[test]
    fn previous() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        assert!(!release(&repo, &mut h, 0));
        assert!(repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn later_stop() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        assert!(stop(&repo, &mut h));
        assert!(!release(&repo, &mut h, 1));
        assert!(h.is_held("input-a"));
    }
    #[test]
    fn repeated() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        stop(&repo, &mut h);
        assert_eq!(h.stops(), 2);
        assert_eq!(repo.queue_hold("s").unwrap().len(), 1);
    }
    #[test]
    fn second() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        add(&db, "b", json!({}));
        stop(&repo, &mut h);
        assert_eq!(repo.queue_hold("s").unwrap().len(), 2);
    }
    #[test]
    fn separate() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        assert!(repo.queue_hold("other").unwrap().is_empty());
    }
    #[test]
    fn cancelled() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        assert!(stop(&repo, &mut h));
        repo.cancel(4, "a").unwrap();
        assert!(!h.queue_held(&repo.list("s", true).unwrap()));
    }
}

mod snapshot {
    use super::*;
    #[test]
    fn no_effect() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let h = QueueHold::default();
        original(&db);
        let selection = StopCandidates::read(&repo, "s", 4, 3, &transfer()).unwrap();
        drop(selection);
        assert!(h.stops() == 0 && repo.queue_hold("s").unwrap().is_empty());
    }
    #[test]
    fn new_input() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        let selection = StopCandidates::read(&repo, "s", 4, 3, &transfer()).unwrap();
        add(&db, "b", json!({}));
        selection.arm(&mut h, &repo).unwrap();
        assert!(!h.is_held("input-b"));
    }
    #[test]
    fn moved() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        let selection = StopCandidates::read(&repo, "s", 4, 3, &transfer()).unwrap();
        db.execute(
            "UPDATE session_admissions SET target_session_id='other'",
            [],
        )
        .unwrap();
        selection.arm(&mut h, &repo).unwrap();
        assert!(repo.queue_hold("other").unwrap().contains("input-a"));
    }
    #[test]
    fn cancelled() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        let selection = StopCandidates::read(&repo, "s", 4, 3, &transfer()).unwrap();
        repo.cancel(4, "a").unwrap();
        selection.arm(&mut h, &repo).unwrap();
        assert!(!h.queue_held(&repo.list("s", true).unwrap()));
    }
    #[test]
    fn offline() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        let selection = StopCandidates::read(&repo, "s", 4, 3, &transfer()).unwrap();
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        assert!(selection.arm(&mut h, &repo).is_err());
        assert!(h.is_held("input-a"));
        assert!(repo.queue_hold("s").unwrap().is_empty());
    }
    #[test]
    fn epoch() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        let selection = StopCandidates::read(&repo, "s", 4, 3, &transfer()).unwrap();
        db.execute("UPDATE runtime_epoch SET epoch=5", []).unwrap();
        assert!(selection.arm(&mut h, &repo).is_err());
        assert!(h.is_held("input-a"));
    }
    #[test]
    fn retry() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        let selection = StopCandidates::read(&repo, "s", 4, 3, &transfer()).unwrap();
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        assert!(selection.arm(&mut h, &repo).is_err());
        db.execute_batch("PRAGMA query_only=OFF").unwrap();
        assert!(stop(&repo, &mut h));
        assert!(repo.queue_hold("s").unwrap().contains("input-a"));
    }
}

mod started {
    use super::*;
    #[test]
    fn previous_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "started", 2, 2, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn previous_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "started", 2, 4, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "started", 3, 2, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "started", 3, 4, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "started", 4, 2, None);
        assert!(StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(h.is_held("input-a"));
        assert!(repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "started", 4, 4, None);
        assert!(StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(h.is_held("input-a"));
        assert!(repo.queue_hold("s").unwrap().contains("input-a"));
    }
}

mod unknown {
    use super::*;
    #[test]
    fn previous_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "unknown", 2, 2, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn previous_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "unknown", 2, 4, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "unknown", 3, 2, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "unknown", 3, 4, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "unknown", 4, 2, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "unknown", 4, 4, None);
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
}

mod steering {
    use super::*;
    #[test]
    fn previous_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 2, 2, Some("steering"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn previous_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 2, 4, Some("steering"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 2, Some("steering"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steering"));
        assert!(StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(h.is_held("input-a"));
        assert!(repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 4, 2, Some("steering"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 4, 4, Some("steering"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
}

mod cancelled {
    use super::*;
    #[test]
    fn previous_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 2, 2, Some("cancelled"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn previous_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 2, 4, Some("cancelled"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 2, Some("cancelled"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("cancelled"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 4, 2, Some("cancelled"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 4, 4, Some("cancelled"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
}

mod interrupted {
    use super::*;
    #[test]
    fn previous_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 2, 2, Some("interrupted"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn previous_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 2, 4, Some("interrupted"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 2, Some("interrupted"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("interrupted"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 4, 2, Some("interrupted"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 4, 4, Some("interrupted"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
}

mod steered {
    use super::*;
    #[test]
    fn previous_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 2, 2, Some("steered"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn previous_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 2, 4, Some("steered"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 2, Some("steered"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn matching_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steered"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_old() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 4, 2, Some("steered"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn next_current() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 4, 4, Some("steered"));
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert!(!h.is_held("input-a"));
        assert!(!repo.queue_hold("s").unwrap().contains("input-a"));
    }
}

mod tickets {
    use super::*;
    #[test]
    fn confirmed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steering"));
        let mut t = transfer();
        t.insert("a".into(), Transfer::Confirmed(true));
        assert!(StopCandidates::read(&repo, "s", 4, 3, &t)
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
    }
    #[test]
    fn returned() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steering"));
        let mut t = transfer();
        t.insert("a".into(), Transfer::Confirmed(false));
        assert!(StopCandidates::read(&repo, "s", 4, 3, &t)
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
    }
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steering"));
        let mut t = transfer();
        t.insert("a".into(), Transfer::Evidence(SteerEvidence::Unknown));
        assert!(StopCandidates::read(&repo, "s", 4, 3, &t)
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
    }
    #[test]
    fn consumed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steering"));
        let mut t = transfer();
        t.insert("a".into(), Transfer::Evidence(SteerEvidence::Consumed));
        assert!(StopCandidates::read(&repo, "s", 4, 3, &t)
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
    }
    #[test]
    fn awaiting() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steering"));
        let mut t = transfer();
        t.insert(
            "a".into(),
            Transfer::Evidence(SteerEvidence::NeedsConfirmation),
        );
        assert!(StopCandidates::read(&repo, "s", 4, 3, &t)
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
    }
    #[test]
    fn absent() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steering"));
        assert!(!stop(&repo, &mut h));
    }
    #[test]
    fn other() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steering"));
        db.execute(
            "UPDATE session_admissions SET target_session_id='other'",
            [],
        )
        .unwrap();
        assert!(!StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
    }
    #[test]
    fn queue() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        original(&db);
        mark(&db, "a", "terminal", 3, 4, Some("steering"));
        add(&db, "b", json!({}));
        assert!(StopCandidates::read(&repo, "s", 4, 3, &transfer())
            .unwrap()
            .arm(&mut h, &repo)
            .unwrap());
        assert_eq!(repo.queue_hold("s").unwrap().len(), 2);
    }
}

mod reservations {
    use super::*;
    #[test]
    fn confirmed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        let n = h.in_flight("new", "owner").unwrap();
        h.start_write("new", n);
        assert!(stop(&repo, &mut h));
        h.retire("new", n, true);
        assert!(h.is_held("new"));
    }
    #[test]
    fn failed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        let n = h.in_flight("new", "owner").unwrap();
        h.start_write("new", n);
        assert!(stop(&repo, &mut h));
        h.retire("new", n, false);
        h.finish_call("new", n);
        assert!(!h.is_held("new"));
    }
    #[test]
    fn writing() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        let n = h.in_flight("new", "owner").unwrap();
        h.start_write("new", n);
        assert!(stop(&repo, &mut h));
        h.finish_call("new", n);
        assert!(h.is_held("new"));
    }
    #[test]
    fn caller() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        let n = h.in_flight("new", "owner").unwrap();
        h.start_write("new", n);
        assert!(stop(&repo, &mut h));
        h.retire("new", n, false);
        assert!(h.is_held("new"));
    }
    #[test]
    fn released() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        let n = h.in_flight("new", "owner").unwrap();
        h.start_write("new", n);
        assert!(stop(&repo, &mut h));
        assert!(release(&repo, &mut h, 1));
        h.retire("new", n, true);
        assert!(!h.is_held("new"));
    }
    #[test]
    fn stale() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        let n = h.in_flight("new", "owner").unwrap();
        h.start_write("new", n);
        assert!(stop(&repo, &mut h));
        assert!(!release(&repo, &mut h, 0));
        h.retire("new", n, true);
        assert!(h.is_held("new"));
    }
    #[test]
    fn newer() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        let n = h.in_flight("new", "owner").unwrap();
        h.start_write("new", n);
        assert!(stop(&repo, &mut h));
        let newer = h.in_flight("new", "owner").unwrap();
        assert!(newer > n);
    }
    #[test]
    fn other() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let mut h = QueueHold::default();
        let n = h.in_flight("new", "owner").unwrap();
        h.start_write("new", n);
        assert!(stop(&repo, &mut h));
        assert!(h.in_flight("new", "other").is_err());
        assert_eq!(n, 0);
    }
}
