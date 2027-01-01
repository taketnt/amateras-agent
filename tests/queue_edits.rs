#[path = "transfer/queue.rs"]
pub mod fixture;
use fixture::*;

mod transaction {
    use super::*;
    #[test]
    fn success() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let (new, fresh) = q.replace_queued(&a, &edit()).unwrap();
        assert!(fresh);
        assert_eq!(new.status, AdmissionStatus::Queued);
        assert_eq!(new.request_id, "new");
        assert_eq!(new.principal_id, "owner");
        assert_eq!(new.payload["text"], "edited");
        let old = row(&db, "a");
        assert_eq!(old.outcome.as_deref(), Some("cancelled"));
        assert_eq!(old.status, AdmissionStatus::Terminal);
        assert!(new.seq > old.seq);
    }
    #[test]
    fn legacy() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let p = json!({"session_id":"s","admission_id":"a","request_id":"new","text":"changed"});
        assert_eq!(q.replace_queued(&a, &p).unwrap().0.request_id, "new");
    }
    #[test]
    fn tail() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        let new = q.replace_queued(&a, &edit()).unwrap().0;
        let pending = repo.list("s", true).unwrap();
        assert_eq!(pending[0].admission_id, "b");
        assert_eq!(pending[1], new);
    }
    #[test]
    fn held() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        hold(&db);
        q.replace_queued(&a, &edit()).unwrap();
        assert!(repo.queue_hold("s").unwrap().contains("new"));
    }
    #[test]
    fn unheld() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        q.replace_queued(&a, &edit()).unwrap();
        assert!(repo.queue_hold("s").unwrap().is_empty());
    }
    #[test]
    fn retry() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let (first, _) = q.replace_queued(&a, &edit()).unwrap();
        let (next, fresh) = q.replace_queued(&a, &edit()).unwrap();
        assert!(!fresh);
        assert_eq!(first, next);
        assert_eq!(repo.list("s", false).unwrap().len(), 2);
    }
    #[test]
    fn retry_after_started() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let (first, _) = q.replace_queued(&a, &edit()).unwrap();
        db.execute(
            "UPDATE session_admissions SET status='started',generation=8 WHERE request_id='new'",
            [],
        )
        .unwrap();
        let (next, fresh) = q.replace_queued(&a, &edit()).unwrap();
        assert!(!fresh);
        assert_eq!(next.admission_id, first.admission_id);
        assert_eq!(next.status, AdmissionStatus::Started);
    }
    #[test]
    fn changed_text() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        q.replace_queued(&a, &edit()).unwrap();
        let mut p = edit();
        p["text"] = json!("different");
        reject(q.replace_queued(&a, &p), "admission_conflict");
    }
    #[test]
    fn changed_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        q.replace_queued(&a, &edit()).unwrap();
        let mut p = edit();
        p["submission_id"] = json!("second");
        reject(q.replace_queued(&a, &p), "admission_started");
    }
    #[test]
    fn changed_target() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        q.replace_queued(&a, &edit()).unwrap();
        let mut p = edit();
        p["admission_id"] = json!("b");
        reject(q.replace_queued(&a, &p), "admission_conflict");
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn other_cancelled() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        add(&db, "b", json!({"text":"second"}));
        q.replace_queued(&a, &edit()).unwrap();
        repo.cancel(4, "b").unwrap();
        let mut p = edit();
        p["admission_id"] = json!("b");
        reject(q.replace_queued(&a, &p), "admission_conflict");
    }
    #[test]
    fn wrong_request() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        put(&db, "b", "new", "s", "owner", json!({"text":"new"}));
        reject(q.replace_queued(&a, &edit()), "admission_conflict");
        assert_queued(&db);
    }
    #[test]
    fn sibling_request() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        put(&db, "b", "new", "other", "owner", json!({"text":"other"}));
        q.replace_queued(&a, &edit()).unwrap();
        assert_eq!(repo.list("other", true).unwrap().len(), 1);
    }
    #[test]
    fn other_user() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        put(&db, "b", "new", "s", "guest", json!({"text":"theirs"}));
        q.replace_queued(&a, &edit()).unwrap();
        assert_eq!(row(&db, "b").status, AdmissionStatus::Queued);
    }
    #[test]
    fn gate() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut q = q;
        let stop = stopped();
        q.gate = AdmissionGate::Refuse(&stop);
        reject(q.replace_queued(&a, &edit()), "runtime_draining");
        assert_queued(&db);
    }
    #[test]
    fn epoch() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut q = q;
        q.epoch = 2;
        reject(q.replace_queued(&a, &edit()), "stale_epoch");
        assert_queued(&db);
    }
    #[test]
    fn readonly() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        assert!(q.replace_queued(&a, &edit()).is_err());
        assert_queued(&db);
    }
    #[test]
    fn atomic() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        hold(&db);
        db.execute_batch("CREATE TRIGGER fail_insert BEFORE INSERT ON session_admissions BEGIN SELECT RAISE(ABORT,'stop'); END;").unwrap();
        assert!(q.replace_queued(&a, &edit()).is_err());
        assert_queued(&db);
        assert!(!repo.queue_hold("s").unwrap().contains("new"));
        assert!(repo.find("owner", "s", "new").unwrap().is_none());
    }
    #[test]
    fn rollback_binding() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        db.execute_batch("CREATE TRIGGER fail_meta BEFORE INSERT ON state_meta BEGIN SELECT RAISE(ABORT,'stop'); END;").unwrap();
        assert!(q.replace_queued(&a, &edit()).is_err());
        assert_queued(&db);
    }
    #[test]
    fn unauthorized() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut a = a;
        a.detach("s");
        reject(q.replace_queued(&a, &edit()), "permission_denied");
        assert_queued(&db);
    }
    #[test]
    fn preserve_stage() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut a = a;
        a.stage_image("s", json!({"path":"future","mime":"image/png"}))
            .unwrap();
        let new = q.replace_queued(&a, &edit()).unwrap().0;
        assert_eq!(new.payload.len(), 1);
        assert_eq!(a.staged("s").len(), 1);
    }
}

mod invalid {
    use super::*;
    #[test]
    fn blank() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"text":" "});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn empty() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"text":""});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn nul() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"text":null});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn number() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"text":1});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn map() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"text":{}});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn boolean() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"text":false});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn list() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"text":[]});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn ids() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"request_id":"two"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn same_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"submission_id":"input-a"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn blank_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"submission_id":" "});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn empty_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"submission_id":""});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn null_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"submission_id":null});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn wrong_target() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"admission_id":"absent"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn empty_target() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"admission_id":""});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn other_sid() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"session_id":"other"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn wrong_profile() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"profile":"else"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn bad_kind() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"display_kind":"normal"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn flag_kind() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"display_kind":false});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn preview() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"title_preview":5});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn reply() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"reply_to":{}});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn reply_author() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"reply_to":{"row_id":1,"author":"tool","excerpt":"hi"}});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn reply_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"reply_to":{"author":"user","excerpt":"hi"}});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn reply_text() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"reply_to":{"author":"user","row_id":1,"excerpt":" "}});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn surface() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"surface":"voice-live"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn hud() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"surface":"hud"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn blank_surface() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"surface":""});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn unnamed_files() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"attachments":[]});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn files() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"attachments":[{"path":"file","mime":"image/png"}]});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_turn_author() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"turn_author":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_api_text() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"api_text":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_client() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"client":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_model_override() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"model_override":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_voice_context() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"voice_context":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_clarify_batch() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"clarify_batch":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_local_operator_v1() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"local_operator_v1":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_display_v1() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"display_v1":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_body() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"body":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_steering() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"steering":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_payload() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"payload":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_input_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"input_id":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_queued() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"queued":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_generation() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"generation":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_interrupt_admission_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"interrupt_admission_id":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_command() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"command":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_method() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"method":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_intent() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"intent":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn forbid_principal_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        let extra = json!({"principal_id":"x"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
}

mod unsupported {
    use super::*;
    #[test]
    fn hidden() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","display_v1":{"kind":"hidden"}}),
        );
        reject(q.replace_queued(&a, &edit()), "unsupported_control");
        assert_queued(&db);
    }
    #[test]
    fn media() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","attachments_v1":{"media":[]}}),
        );
        reject(q.replace_queued(&a, &edit()), "unsupported_control");
        assert_queued(&db);
    }
    #[test]
    fn automation() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(&db, "a", json!({"text":"old","local_automation_v1":{}}));
        reject(q.replace_queued(&a, &edit()), "unsupported_control");
        assert_queued(&db);
    }
    #[test]
    fn native() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(&db, "a", json!({"text":"old","native_text_v1":{}}));
        reject(q.replace_queued(&a, &edit()), "unsupported_control");
        assert_queued(&db);
    }
    #[test]
    fn api() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","cli_turn_v1":{"api_text":"x"}}),
        );
        reject(q.replace_queued(&a, &edit()), "unsupported_control");
        assert_queued(&db);
    }
    #[test]
    fn empty() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(&db, "a", json!({"text":" "}));
        reject(q.replace_queued(&a, &edit()), "unsupported_control");
        assert_queued(&db);
    }
    #[test]
    fn model() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","cli_turn_v1":{"model_override":{}}}),
        );
        reject(q.replace_queued(&a, &edit()), "unsupported_control");
        assert_queued(&db);
    }
    #[test]
    fn author() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","cli_turn_v1":{"turn_author":"x"}}),
        );
        reject(q.replace_queued(&a, &edit()), "unsupported_control");
        assert_queued(&db);
    }
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(&db, "a", json!({"text":"old","extra":"x"}));
        reject(q.replace_queued(&a, &edit()), "unsupported_control");
        assert_queued(&db);
    }
}

mod quote {
    use super::*;
    #[test]
    fn carry() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","display_v1":{"reply_to":quote(),"title_preview":"old"},"cli_turn_v1":{"clarify_batch":true},"surface_v1":{"surface":"desktop"}}),
        );
        let v = q.replace_queued(&a, &edit()).unwrap().0.payload;
        assert_eq!(v["display_v1"], json!({"reply_to":quote()}));
        assert_eq!(v["cli_turn_v1"], json!({"clarify_batch":true}));
        assert!(!v.contains_key("surface_v1"));
    }
    #[test]
    fn clear() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","display_v1":{"reply_to":quote(),"title_preview":"old"},"cli_turn_v1":{"clarify_batch":true},"surface_v1":{"surface":"desktop"}}),
        );
        let mut p = edit();
        p["reply_to"] = Value::Null;
        let v = q.replace_queued(&a, &p).unwrap().0.payload;
        assert!(!v.contains_key("display_v1"));
    }
    #[test]
    fn override_quote() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","display_v1":{"reply_to":quote(),"title_preview":"old"},"cli_turn_v1":{"clarify_batch":true},"surface_v1":{"surface":"desktop"}}),
        );
        let mut p = edit();
        p["reply_to"] = json!({"author":"user","message_id":"msg","excerpt":"  hi "});
        let v = q.replace_queued(&a, &p).unwrap().0.payload;
        assert_eq!(
            v["display_v1"]["reply_to"],
            json!({"author":"user","message_id":"msg","excerpt":"hi"})
        );
    }
    #[test]
    fn title() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","display_v1":{"reply_to":quote(),"title_preview":"old"},"cli_turn_v1":{"clarify_batch":true},"surface_v1":{"surface":"desktop"}}),
        );
        let mut p = edit();
        p["title_preview"] = json!("new");
        let v = q.replace_queued(&a, &p).unwrap().0.payload;
        assert_eq!(
            v["display_v1"],
            json!({"reply_to":quote(),"title_preview":"new"})
        );
    }
    #[test]
    fn hidden() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","display_v1":{"reply_to":quote(),"title_preview":"old"},"cli_turn_v1":{"clarify_batch":true},"surface_v1":{"surface":"desktop"}}),
        );
        let mut p = edit();
        p["display_kind"] = json!("hidden");
        let v = q.replace_queued(&a, &p).unwrap().0;
        assert_eq!(v.payload["display_v1"]["kind"], "hidden");
        assert_eq!(queued_controls(&v, "cli", true), ["send_next"]);
    }
    #[test]
    fn repeat() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","display_v1":{"reply_to":quote(),"title_preview":"old"},"cli_turn_v1":{"clarify_batch":true},"surface_v1":{"surface":"desktop"}}),
        );
        let first = q.replace_queued(&a, &edit()).unwrap().0;
        assert_eq!(q.replace_queued(&a, &edit()).unwrap().0, first);
    }
    #[test]
    fn changed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        add(
            &db,
            "a",
            json!({"text":"old","display_v1":{"reply_to":quote(),"title_preview":"old"},"cli_turn_v1":{"clarify_batch":true},"surface_v1":{"surface":"desktop"}}),
        );
        q.replace_queued(&a, &edit()).unwrap();
        let mut p = edit();
        p["reply_to"] = Value::Null;
        reject(q.replace_queued(&a, &p), "admission_conflict");
    }
}

mod presentation {
    use super::*;
    #[test]
    fn cli() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        p["surface"] = json!("cli");
        let r = q.replace_queued(&a, &p).unwrap().0;
        assert_eq!(r.payload["surface_v1"], json!({"surface":"cli"}));
    }
    #[test]
    fn desktop() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        p["surface"] = json!("desktop");
        let r = q.replace_queued(&a, &p).unwrap().0;
        assert_eq!(r.payload["surface_v1"], json!({"surface":"desktop"}));
    }
    #[test]
    fn tui() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        p["surface"] = json!("tui");
        let r = q.replace_queued(&a, &p).unwrap().0;
        assert_eq!(r.payload["surface_v1"], json!({"surface":"tui"}));
    }
}

mod valid {
    use super::*;
    #[test]
    fn long_id() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        p["submission_id"] = json!("界".repeat(1024));
        assert!(q.replace_queued(&a, &p).is_ok());
    }
    #[test]
    fn over_limit() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        p["submission_id"] = json!("界".repeat(1025));
        assert!(q.replace_queued(&a, &p).is_err());
        assert_queued(&db);
    }
    #[test]
    fn spaces() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        p["text"] = json!("  a\nb  ");
        let v = q.replace_queued(&a, &p).unwrap().0;
        assert_eq!(v.payload["text"], p["text"]);
    }
    #[test]
    fn title_limit() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        p["title_preview"] = json!("界".repeat(2000));
        let v = q.replace_queued(&a, &p).unwrap().0;
        assert_eq!(v.payload["display_v1"]["title_preview"], "界".repeat(1000));
    }
    #[test]
    fn null_fields() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        let mut p = edit();
        for k in [
            "display_kind",
            "title_preview",
            "surface",
            "attachments",
            "reply_to",
        ] {
            p[k] = Value::Null;
        }
        assert_eq!(q.replace_queued(&a, &p).unwrap().0.payload.len(), 1);
    }
}
