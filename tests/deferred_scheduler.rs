#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;

#[path = "transfer/compaction.rs"]
pub mod compaction;
#[path = "transfer/policy.rs"]
pub mod policy;
#[path = "transfer/reset.rs"]
pub mod reset;
use policy::*;

#[path = "transfer/deferred.rs"]
pub mod pending;
use client::*;
use pending::*;

use amateras_agent::{
    gateway::{
        session_authority::{AuthorityHost, SessionAuthority},
        session_contract::{
            SessionActor, SessionAuthority as AuthorityApi, SessionCreate, SessionRef,
        },
        session_execution::{Turn, TurnResult},
        session_queue_batch::BatchPolicy,
    },
    persistence::{
        authority::admissions::{AdmissionGate, AdmissionRecord},
        sqlite::authority::admissions::SQLiteAdmissionRepository,
    },
};
use std::{
    cell::{Cell, RefCell},
    future::Future,
    task::{Context, Poll, Waker},
};
struct Local(bool);
impl BatchPolicy for Local {
    fn local(&self) -> bool {
        self.0
    }
    fn api_server(&self) -> bool {
        false
    }
    fn watched(&self) -> bool {
        false
    }
    fn closed_by_user(&self) -> bool {
        false
    }
    fn viewer(&self, _: &AdmissionRecord) -> bool {
        false
    }
    fn validate(&self, _: &AdmissionRecord) -> bool {
        false
    }
    fn anchor_and_privacy(&self, _: &AdmissionRecord) -> Option<Value> {
        None
    }
    fn media_allowed(&self, _: u64) -> bool {
        false
    }
}
struct Scheduler<'a> {
    runtime: &'a SQLiteSessionRuntimeRepository,
    host: RefCell<Owner>,
    local: bool,
    attempts: RefCell<Vec<bool>>,
    policies: Cell<usize>,
    fail: Cell<bool>,
}
impl AuthorityHost for Scheduler<'_> {
    type Policy = Local;
    fn authorize(&self, _: &SessionActor, _: &SessionRef, _: &str) -> ControlResult<()> {
        Ok(())
    }
    fn create(&self, _: &SessionActor, _: SessionCreate) -> ControlResult<SessionRef> {
        unreachable!()
    }
    fn revision(&self, _: &SessionRef) -> ControlResult<(u64, u64)> {
        Ok((0, 0))
    }
    fn policy(&self, _: &SessionRef) -> ControlResult<Local> {
        self.policies.set(self.policies.get() + 1);
        Ok(Local(self.local))
    }
    fn gate(&self) -> AdmissionGate<'_> {
        AdmissionGate::Open
    }
    fn execute(&self, _: &Turn<'_>) -> TurnResult {
        panic!("invalid queued row must not execute")
    }
    fn filter(&self, s: &str) -> String {
        s.into()
    }
    fn before_local_claim(
        &self,
        target: &SessionRef,
        epoch: i64,
        reask: bool,
    ) -> ControlResult<bool> {
        self.attempts.borrow_mut().push(reask);
        if self.fail.replace(false) {
            return Err(AuthorityRefusal::new("storage_unavailable"));
        }
        apply_pending(
            self.runtime,
            epoch,
            &target.profile_id,
            &actor(&["read", "control"]),
            &target.session_id,
            &mut *self.host.borrow_mut(),
            reask,
        )?;
        Ok(true)
    }
}
mod scheduled {
    use super::*;
    fn check(depth: usize, kind: &str, scenario: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner {
            warnings: vec![json!({"kind":"policy","message":"Confirm"})],
            ..Default::default()
        };
        admit(&db, &target, "started", Some(1));
        queue(&repo, &mut h, &request(kind, "choose")).unwrap();
        finish(&db);
        assert_eq!(
            drain(&repo, &mut h, false).unwrap()[0]["status"],
            "confirmation_required"
        );
        let scheduler = Scheduler {
            runtime: &repo,
            host: RefCell::new(h),
            local: scenario != "remote",
            attempts: RefCell::default(),
            policies: Cell::new(0),
            fail: Cell::new(scenario == "error"),
        };
        let admissions = SQLiteAdmissionRepository::new(&db);
        let authority =
            SessionAuthority::new(&admissions, &scheduler, "work", "instance", 4).unwrap();
        let session = SessionRef {
            session_id: root(),
            profile_id: "work".into(),
        };
        let viewer = SessionActor {
            subject: "owner".into(),
            profile_id: "work".into(),
            transport_id: "viewer".into(),
            capabilities: ["session:read".into()].into(),
        };
        if scenario != "detached" {
            for _ in 0..if scenario == "twice" { 2 } else { 1 } {
                let future = authority.attach(&viewer, &session, false, None);
                let mut future = std::pin::pin!(future);
                let Poll::Ready(res) = future
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                else {
                    panic!()
                };
                res.unwrap();
            }
        }
        admit(&db, &root(), "queued", None);
        assert!(authority.schedule(&session).unwrap());
        match scenario {
            "started" | "unknown" => admit(&db, &root(), scenario, Some(1)),
            "canceled" => finish(&db),
            _ => {}
        }
        let r = authority.run_next();
        if matches!(scenario, "unknown" | "error") {
            assert_eq!(
                r.err().unwrap().reason,
                if scenario == "error" {
                    "storage_unavailable"
                } else {
                    "unknown_execution"
                }
            );
        } else {
            assert!(r.unwrap().is_none());
        }
        if matches!(scenario, "started" | "unknown" | "remote" | "canceled") {
            assert!(scheduler.attempts.borrow().is_empty());
            assert_eq!(scheduler.host.borrow().times("model"), 1);
            return;
        }
        if scenario == "error" {
            assert!(authority.schedule(&session).unwrap());
            authority.run_next().unwrap();
        }
        assert_eq!(
            scheduler.host.borrow().times("model"),
            if scenario == "detached" { 1 } else { 2 }
        );
        assert_eq!(
            scheduler.policies.get(),
            if scenario == "error" { 3 } else { 2 }
        );
        assert!(authority.schedule(&session).unwrap());
        authority.run_next().unwrap();
        let attempts = scheduler.attempts.borrow();
        assert_eq!(attempts[0], scenario != "detached");
        assert_eq!(attempts.last(), Some(&false));
        if scenario == "error" {
            assert!(attempts[1])
        }
        assert_eq!(
            scheduler.host.borrow().times("model"),
            if scenario == "detached" { 1 } else { 2 }
        );
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_attach, 0, "model", "attach");
    case!(root_model_twice, 0, "model", "twice");
    case!(root_model_error, 0, "model", "error");
    case!(root_model_detached, 0, "model", "detached");
    case!(root_model_remote, 0, "model", "remote");
    case!(root_model_started, 0, "model", "started");
    case!(root_model_unknown, 0, "model", "unknown");
    case!(root_model_canceled, 0, "model", "canceled");
    case!(root_other_attach, 0, "other", "attach");
    case!(root_other_twice, 0, "other", "twice");
    case!(root_other_error, 0, "other", "error");
    case!(root_other_detached, 0, "other", "detached");
    case!(root_other_remote, 0, "other", "remote");
    case!(root_other_started, 0, "other", "started");
    case!(root_other_unknown, 0, "other", "unknown");
    case!(root_other_canceled, 0, "other", "canceled");
    case!(root_inline_attach, 0, "inline", "attach");
    case!(root_inline_twice, 0, "inline", "twice");
    case!(root_inline_error, 0, "inline", "error");
    case!(root_inline_detached, 0, "inline", "detached");
    case!(root_inline_remote, 0, "inline", "remote");
    case!(root_inline_started, 0, "inline", "started");
    case!(root_inline_unknown, 0, "inline", "unknown");
    case!(root_inline_canceled, 0, "inline", "canceled");
    case!(child_model_attach, 1, "model", "attach");
    case!(child_model_twice, 1, "model", "twice");
    case!(child_model_error, 1, "model", "error");
    case!(child_model_detached, 1, "model", "detached");
    case!(child_model_remote, 1, "model", "remote");
    case!(child_model_started, 1, "model", "started");
    case!(child_model_unknown, 1, "model", "unknown");
    case!(child_model_canceled, 1, "model", "canceled");
    case!(child_other_attach, 1, "other", "attach");
    case!(child_other_twice, 1, "other", "twice");
    case!(child_other_error, 1, "other", "error");
    case!(child_other_detached, 1, "other", "detached");
    case!(child_other_remote, 1, "other", "remote");
    case!(child_other_started, 1, "other", "started");
    case!(child_other_unknown, 1, "other", "unknown");
    case!(child_other_canceled, 1, "other", "canceled");
    case!(child_inline_attach, 1, "inline", "attach");
    case!(child_inline_twice, 1, "inline", "twice");
    case!(child_inline_error, 1, "inline", "error");
    case!(child_inline_detached, 1, "inline", "detached");
    case!(child_inline_remote, 1, "inline", "remote");
    case!(child_inline_started, 1, "inline", "started");
    case!(child_inline_unknown, 1, "inline", "unknown");
    case!(child_inline_canceled, 1, "inline", "canceled");
    case!(grandchild_model_attach, 2, "model", "attach");
    case!(grandchild_model_twice, 2, "model", "twice");
    case!(grandchild_model_error, 2, "model", "error");
    case!(grandchild_model_detached, 2, "model", "detached");
    case!(grandchild_model_remote, 2, "model", "remote");
    case!(grandchild_model_started, 2, "model", "started");
    case!(grandchild_model_unknown, 2, "model", "unknown");
    case!(grandchild_model_canceled, 2, "model", "canceled");
    case!(grandchild_other_attach, 2, "other", "attach");
    case!(grandchild_other_twice, 2, "other", "twice");
    case!(grandchild_other_error, 2, "other", "error");
    case!(grandchild_other_detached, 2, "other", "detached");
    case!(grandchild_other_remote, 2, "other", "remote");
    case!(grandchild_other_started, 2, "other", "started");
    case!(grandchild_other_unknown, 2, "other", "unknown");
    case!(grandchild_other_canceled, 2, "other", "canceled");
    case!(grandchild_inline_attach, 2, "inline", "attach");
    case!(grandchild_inline_twice, 2, "inline", "twice");
    case!(grandchild_inline_error, 2, "inline", "error");
    case!(grandchild_inline_detached, 2, "inline", "detached");
    case!(grandchild_inline_remote, 2, "inline", "remote");
    case!(grandchild_inline_started, 2, "inline", "started");
    case!(grandchild_inline_unknown, 2, "inline", "unknown");
    case!(grandchild_inline_canceled, 2, "inline", "canceled");
}
mod restart {
    use super::*;
    fn check(depth: usize, kind: &str, case: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner {
            persistent: true,
            ..Default::default()
        };
        admit(&db, &target, "started", Some(1));
        let p = request(kind, "prior");
        queue(&repo, &mut h, &p).unwrap();
        let slot = deferred(&db);
        finish(&db);
        drain(&repo, &mut h, false).unwrap();
        assert_eq!(count(&h, "commit"), 1);
        if case == "newer" {
            let mut newer = request("other", "newer");
            newer["expected_revision"] = json!(1);
            newer["expected_generation"] = json!(1);
            queue(&repo, &mut h, &newer).unwrap();
        }
        stage(&db, slot.clone());
        if case == "deny" {
            h.revoked = true
        }
        if case == "busy" {
            admit(&db, &target, "started", Some(2))
        }
        let events = h.events.clone();
        let before = stored(&db);
        let r = drain(&repo, &mut h, true);
        match case {
            "deny" => assert_eq!(r.unwrap_err().reason, "permission_denied"),
            "busy" => assert_eq!(r.unwrap_err().reason, "session_busy"),
            _ => assert!(r.unwrap().is_empty()),
        }
        assert_eq!(h.events, events);
        assert_eq!(before, stored(&db));
        assert_eq!(
            deferred(&db),
            if matches!(case, "busy" | "deny") {
                slot
            } else {
                Value::Null
            }
        );
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_retry, 0, "model", "retry");
    case!(root_model_newer, 0, "model", "newer");
    case!(root_model_deny, 0, "model", "deny");
    case!(root_model_busy, 0, "model", "busy");
    case!(root_inline_retry, 0, "inline", "retry");
    case!(root_inline_newer, 0, "inline", "newer");
    case!(root_inline_deny, 0, "inline", "deny");
    case!(root_inline_busy, 0, "inline", "busy");
    case!(root_reset_retry, 0, "reset", "retry");
    case!(root_reset_newer, 0, "reset", "newer");
    case!(root_reset_deny, 0, "reset", "deny");
    case!(root_reset_busy, 0, "reset", "busy");
    case!(root_other_retry, 0, "other", "retry");
    case!(root_other_newer, 0, "other", "newer");
    case!(root_other_deny, 0, "other", "deny");
    case!(root_other_busy, 0, "other", "busy");
    case!(root_reasoning_retry, 0, "reasoning", "retry");
    case!(root_reasoning_newer, 0, "reasoning", "newer");
    case!(root_reasoning_deny, 0, "reasoning", "deny");
    case!(root_reasoning_busy, 0, "reasoning", "busy");
    case!(root_clear_retry, 0, "clear", "retry");
    case!(root_clear_newer, 0, "clear", "newer");
    case!(root_clear_deny, 0, "clear", "deny");
    case!(root_clear_busy, 0, "clear", "busy");
    case!(root_persistent_retry, 0, "persistent", "retry");
    case!(root_persistent_newer, 0, "persistent", "newer");
    case!(root_persistent_deny, 0, "persistent", "deny");
    case!(root_persistent_busy, 0, "persistent", "busy");
    case!(child_model_retry, 1, "model", "retry");
    case!(child_model_newer, 1, "model", "newer");
    case!(child_model_deny, 1, "model", "deny");
    case!(child_model_busy, 1, "model", "busy");
    case!(child_inline_retry, 1, "inline", "retry");
    case!(child_inline_newer, 1, "inline", "newer");
    case!(child_inline_deny, 1, "inline", "deny");
    case!(child_inline_busy, 1, "inline", "busy");
    case!(child_reset_retry, 1, "reset", "retry");
    case!(child_reset_newer, 1, "reset", "newer");
    case!(child_reset_deny, 1, "reset", "deny");
    case!(child_reset_busy, 1, "reset", "busy");
    case!(child_other_retry, 1, "other", "retry");
    case!(child_other_newer, 1, "other", "newer");
    case!(child_other_deny, 1, "other", "deny");
    case!(child_other_busy, 1, "other", "busy");
    case!(child_reasoning_retry, 1, "reasoning", "retry");
    case!(child_reasoning_newer, 1, "reasoning", "newer");
    case!(child_reasoning_deny, 1, "reasoning", "deny");
    case!(child_reasoning_busy, 1, "reasoning", "busy");
    case!(child_clear_retry, 1, "clear", "retry");
    case!(child_clear_newer, 1, "clear", "newer");
    case!(child_clear_deny, 1, "clear", "deny");
    case!(child_clear_busy, 1, "clear", "busy");
    case!(child_persistent_retry, 1, "persistent", "retry");
    case!(child_persistent_newer, 1, "persistent", "newer");
    case!(child_persistent_deny, 1, "persistent", "deny");
    case!(child_persistent_busy, 1, "persistent", "busy");
    case!(grandchild_model_retry, 2, "model", "retry");
    case!(grandchild_model_newer, 2, "model", "newer");
    case!(grandchild_model_deny, 2, "model", "deny");
    case!(grandchild_model_busy, 2, "model", "busy");
    case!(grandchild_inline_retry, 2, "inline", "retry");
    case!(grandchild_inline_newer, 2, "inline", "newer");
    case!(grandchild_inline_deny, 2, "inline", "deny");
    case!(grandchild_inline_busy, 2, "inline", "busy");
    case!(grandchild_reset_retry, 2, "reset", "retry");
    case!(grandchild_reset_newer, 2, "reset", "newer");
    case!(grandchild_reset_deny, 2, "reset", "deny");
    case!(grandchild_reset_busy, 2, "reset", "busy");
    case!(grandchild_other_retry, 2, "other", "retry");
    case!(grandchild_other_newer, 2, "other", "newer");
    case!(grandchild_other_deny, 2, "other", "deny");
    case!(grandchild_other_busy, 2, "other", "busy");
    case!(grandchild_reasoning_retry, 2, "reasoning", "retry");
    case!(grandchild_reasoning_newer, 2, "reasoning", "newer");
    case!(grandchild_reasoning_deny, 2, "reasoning", "deny");
    case!(grandchild_reasoning_busy, 2, "reasoning", "busy");
    case!(grandchild_clear_retry, 2, "clear", "retry");
    case!(grandchild_clear_newer, 2, "clear", "newer");
    case!(grandchild_clear_deny, 2, "clear", "deny");
    case!(grandchild_clear_busy, 2, "clear", "busy");
    case!(grandchild_persistent_retry, 2, "persistent", "retry");
    case!(grandchild_persistent_newer, 2, "persistent", "newer");
    case!(grandchild_persistent_deny, 2, "persistent", "deny");
    case!(grandchild_persistent_busy, 2, "persistent", "busy");
}
mod destination {
    use super::*;
    fn check(depth: usize, kind: &str, case: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner::default();
        admit(&db, &target, "started", Some(1));
        queue(&repo, &mut h, &request(kind, "choice")).unwrap();
        let mut p = request("persistent", "reasoning");
        p["payload"]["effort"] = json!(match case {
            "uppercase" => "PERSISTENT",
            "padded" => " Persistent ",
            _ => "persistent",
        });
        queue(&repo, &mut h, &p).unwrap();
        finish(&db);
        let notices = drain(&repo, &mut h, false).unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0]["operation"], "reasoning");
        assert_eq!(notices[0]["status"], "refused");
        assert_eq!(h.events[0], "commit");
        assert_eq!(count(&h, "update"), 2);
        assert!(deferred(&db).is_null());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_persistent, 0, "model", "persistent");
    case!(root_model_uppercase, 0, "model", "uppercase");
    case!(root_model_padded, 0, "model", "padded");
    case!(root_other_persistent, 0, "other", "persistent");
    case!(root_other_uppercase, 0, "other", "uppercase");
    case!(root_other_padded, 0, "other", "padded");
    case!(root_reset_persistent, 0, "reset", "persistent");
    case!(root_reset_uppercase, 0, "reset", "uppercase");
    case!(root_reset_padded, 0, "reset", "padded");
    case!(child_model_persistent, 1, "model", "persistent");
    case!(child_model_uppercase, 1, "model", "uppercase");
    case!(child_model_padded, 1, "model", "padded");
    case!(child_other_persistent, 1, "other", "persistent");
    case!(child_other_uppercase, 1, "other", "uppercase");
    case!(child_other_padded, 1, "other", "padded");
    case!(child_reset_persistent, 1, "reset", "persistent");
    case!(child_reset_uppercase, 1, "reset", "uppercase");
    case!(child_reset_padded, 1, "reset", "padded");
    case!(grandchild_model_persistent, 2, "model", "persistent");
    case!(grandchild_model_uppercase, 2, "model", "uppercase");
    case!(grandchild_model_padded, 2, "model", "padded");
    case!(grandchild_other_persistent, 2, "other", "persistent");
    case!(grandchild_other_uppercase, 2, "other", "uppercase");
    case!(grandchild_other_padded, 2, "other", "padded");
    case!(grandchild_reset_persistent, 2, "reset", "persistent");
    case!(grandchild_reset_uppercase, 2, "reset", "uppercase");
    case!(grandchild_reset_padded, 2, "reset", "padded");
}
