#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/reset.rs"]
pub mod reset;
use fixture::*;
use reset::*;
#[path = "transfer/branch_client.rs"]
pub mod client;
use amateras_agent::{
    gateway::{
        session_local_recovery::LocalRoutes,
        session_mutations::{delete_session, DeleteOwner},
    },
    tui_gateway::method_ctx::WithDeletion,
};
use client::*;
struct Owner {
    host: Host,
    rule: OwnerRule,
    routes: LocalRoutes,
    events: Vec<Vec<String>>,
    stages: Vec<&'static str>,
    fail: Option<&'static str>,
    evicted: Vec<String>,
}
impl Owner {
    fn new(db: &Connection) -> Self {
        let mut routes = LocalRoutes::default();
        routes.entries.insert(route(), routed(db));
        routes.live.insert(root(), json!({"route":route()}));
        routes.pending_policy.insert(root());
        routes.policies.insert(root(), json!({"private":true}));
        routes.revision.insert(root(), 9);
        Self {
            host: Host::default(),
            rule: OwnerRule {
                host_subject: "owner".into(),
                login_providers: Default::default(),
                messaging_labels: Default::default(),
            },
            routes,
            events: vec![],
            stages: vec![],
            fail: None,
            evicted: vec![],
        }
    }
    fn step(&mut self, key: &'static str) -> ControlResult<()> {
        self.stages.push(key);
        if self.fail == Some(key) {
            self.fail = None;
            return Err(AuthorityRefusal::new("storage_unavailable"));
        }
        Ok(())
    }
}
impl Handler for Owner {
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s) && self.events.is_empty()
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.call(a, m, p)
    }
}
impl DeleteOwner for Owner {
    fn authorize_delete(
        &self,
        a: &AuthorityConnection,
        s: &str,
        replay: bool,
    ) -> ControlResult<()> {
        if !replay && !self.owns(a, s) {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        self.host.authorize_branch(a, s)
    }
    fn owner_rule(&self) -> &OwnerRule {
        &self.rule
    }
    fn media_root(&self) -> Option<&str> {
        None
    }
    fn deleted(&mut self, ids: &[String]) {
        self.events.push(ids.to_vec());
        self.stages.push("event")
    }
    fn retire_live(&mut self, ids: &[String]) {
        self.evicted.extend(self.routes.retire_deleted(ids));
        self.stages.push("live")
    }
    fn fence_routes(&mut self, ids: &[String]) -> ControlResult<()> {
        assert_eq!(ids, self.events[0]);
        self.step("fence")
    }
    fn collect_retired_media(&mut self) -> ControlResult<()> {
        self.step("media")
    }
}
fn request() -> Value {
    let mut p = params(json!({"keep_pinned":false}));
    p["operation"] = json!("delete");
    p
}
fn setup(depth: usize) -> (SQLiteSessionRuntimeRepository, Owner) {
    let db = ready();
    for i in 0..depth {
        compress(&db, &format!("tip-{i}"))
    }
    let host = Owner::new(&db);
    (store(db), host)
}
mod delivery {
    use super::*;
    fn check(depth: usize, fail: &'static str, case: &str) {
        let (db, mut owner) = setup(depth);
        owner.fail = Some(fail);
        let mut h = WithDeletion {
            runtime: &db,
            epoch: 4,
            profile: "work",
            host: &mut owner,
        };
        let mut t = link();
        let resumed = rpc(
            &mut t,
            &mut h,
            "session.resume",
            json!({"session_id":root()}),
        );
        assert!(resumed.get("result").is_some(), "{resumed}");
        let mut p = request();
        let r = rpc(&mut t, &mut h, "session.mutate", p.clone());
        assert_eq!(r.get("result").is_some(), fail == "normal", "{r}");
        assert_eq!(h.host.events.len(), 1);
        assert_eq!(h.host.events[0].len(), depth + 1);
        assert_eq!(h.host.events[0][0], root());
        for sid in &h.host.events[0] {
            assert!(db.retired_session(sid).unwrap())
        }
        assert!(db.has_mutation_receipt("owner", &root(), "copy").unwrap());
        assert_eq!(h.host.evicted, [route()]);
        assert!(
            h.host.routes.entries.is_empty()
                && h.host.routes.live.is_empty()
                && h.host.routes.policies.is_empty()
                && h.host.routes.pending_policy.is_empty()
                && h.host.routes.revision.is_empty()
        );
        if fail == "fence" {
            assert_eq!(h.host.stages, ["event", "live", "fence"])
        } else {
            assert_eq!(h.host.stages, ["event", "live", "fence", "media"])
        }
        h.host.stages.clear();
        if case == "conflict" {
            p["payload"]["keep_pinned"] = json!(true)
        }
        if case == "denied" {
            h.host.host.revoked = true
        }
        let again = rpc(&mut t, &mut h, "session.mutate", p.clone());
        if matches!(case, "retry" | "twice") {
            assert_eq!(
                again["result"]["deleted_ids"],
                json!(h.host.events[0]),
                "{again}"
            );
            assert_eq!(again["result"]["revision"], 1);
            assert_eq!(again["result"]["execution_generation"], 0);
            assert_eq!(h.host.stages, ["live", "fence", "media"]);
            if case == "twice" {
                assert_eq!(rpc(&mut t, &mut h, "session.mutate", p), again)
            }
        } else {
            assert!(again.get("error").is_some(), "{again}");
            assert!(h.host.stages.is_empty())
        }
        assert_eq!(h.host.events.len(), 1);
        assert_eq!(h.host.evicted, [route()])
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_normal_retry, 0, "normal", "retry");
    case!(depth0_normal_conflict, 0, "normal", "conflict");
    case!(depth0_normal_denied, 0, "normal", "denied");
    case!(depth0_normal_twice, 0, "normal", "twice");
    case!(depth0_fence_retry, 0, "fence", "retry");
    case!(depth0_fence_conflict, 0, "fence", "conflict");
    case!(depth0_fence_denied, 0, "fence", "denied");
    case!(depth0_fence_twice, 0, "fence", "twice");
    case!(depth0_media_retry, 0, "media", "retry");
    case!(depth0_media_conflict, 0, "media", "conflict");
    case!(depth0_media_denied, 0, "media", "denied");
    case!(depth0_media_twice, 0, "media", "twice");
    case!(depth1_normal_retry, 1, "normal", "retry");
    case!(depth1_normal_conflict, 1, "normal", "conflict");
    case!(depth1_normal_denied, 1, "normal", "denied");
    case!(depth1_normal_twice, 1, "normal", "twice");
    case!(depth1_fence_retry, 1, "fence", "retry");
    case!(depth1_fence_conflict, 1, "fence", "conflict");
    case!(depth1_fence_denied, 1, "fence", "denied");
    case!(depth1_fence_twice, 1, "fence", "twice");
    case!(depth1_media_retry, 1, "media", "retry");
    case!(depth1_media_conflict, 1, "media", "conflict");
    case!(depth1_media_denied, 1, "media", "denied");
    case!(depth1_media_twice, 1, "media", "twice");
    case!(depth2_normal_retry, 2, "normal", "retry");
    case!(depth2_normal_conflict, 2, "normal", "conflict");
    case!(depth2_normal_denied, 2, "normal", "denied");
    case!(depth2_normal_twice, 2, "normal", "twice");
    case!(depth2_fence_retry, 2, "fence", "retry");
    case!(depth2_fence_conflict, 2, "fence", "conflict");
    case!(depth2_fence_denied, 2, "fence", "denied");
    case!(depth2_fence_twice, 2, "fence", "twice");
    case!(depth2_media_retry, 2, "media", "retry");
    case!(depth2_media_conflict, 2, "media", "conflict");
    case!(depth2_media_denied, 2, "media", "denied");
    case!(depth2_media_twice, 2, "media", "twice");
    case!(depth4_normal_retry, 4, "normal", "retry");
    case!(depth4_normal_conflict, 4, "normal", "conflict");
    case!(depth4_normal_denied, 4, "normal", "denied");
    case!(depth4_normal_twice, 4, "normal", "twice");
    case!(depth4_fence_retry, 4, "fence", "retry");
    case!(depth4_fence_conflict, 4, "fence", "conflict");
    case!(depth4_fence_denied, 4, "fence", "denied");
    case!(depth4_fence_twice, 4, "fence", "twice");
    case!(depth4_media_retry, 4, "media", "retry");
    case!(depth4_media_conflict, 4, "media", "conflict");
    case!(depth4_media_denied, 4, "media", "denied");
    case!(depth4_media_twice, 4, "media", "twice");
}
mod reject {
    use super::*;
    fn check(depth: usize, case: &str) {
        let (db, mut h) = setup(depth);
        let mut p = request();
        let mut a = match case {
            "read" => actor(&["read"]),
            "control" => actor(&["control"]),
            _ => actor(&["control", "read"]),
        };
        match case {
            "pinned" => p["payload"]["keep_pinned"] = json!(true),
            "generation" => p["expected_generation"] = json!(1),
            "revision" => p["expected_revision"] = json!(1),
            "missing_generation" => {
                p.as_object_mut().unwrap().remove("expected_generation");
            }
            "extra" => p["owner"] = json!("else"),
            "extra_payload" => p["payload"]["media_root"] = json!("fake"),
            "malformed" => p["payload"] = Value::Null,
            "first" => h.host.deny_at = Some(1),
            "second" => h.host.deny_at = Some(2),
            "detached" => {
                a.detach(&root());
            }
            "closed" => a.close(),
            "blank" => p["request_id"] = json!(" "),
            "foreign" => p["session_id"] = json!("other"),
            "missing_id" => {
                p.as_object_mut().unwrap().remove("request_id");
            }
            "branch" => p["operation"] = json!("branch"),
            "bad_flag" => p["payload"]["keep_pinned"] = json!(1),
            _ => {}
        }
        let result = delete_session(
            &db,
            if case == "epoch" { 3 } else { 4 },
            if case == "profile" { "other" } else { "work" },
            &a,
            &p,
            &mut h,
        );
        let err = result.unwrap_err();
        if case == "pinned" {
            assert_eq!(err.reason, "session_pinned");
            assert_eq!(err.field.as_deref(), Some("session_id"))
        }
        assert!(h.stages.is_empty());
        assert_eq!(h.routes.entries.len(), 1);
        assert!(!db.retired_session(&root()).unwrap());
        assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap())
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_pinned, 0, "pinned");
    case!(depth0_generation, 0, "generation");
    case!(depth0_missing_generation, 0, "missing_generation");
    case!(depth0_revision, 0, "revision");
    case!(depth0_extra, 0, "extra");
    case!(depth0_extra_payload, 0, "extra_payload");
    case!(depth0_malformed, 0, "malformed");
    case!(depth0_first, 0, "first");
    case!(depth0_second, 0, "second");
    case!(depth0_read, 0, "read");
    case!(depth0_control, 0, "control");
    case!(depth0_detached, 0, "detached");
    case!(depth0_closed, 0, "closed");
    case!(depth0_profile, 0, "profile");
    case!(depth0_epoch, 0, "epoch");
    case!(depth0_blank, 0, "blank");
    case!(depth0_foreign, 0, "foreign");
    case!(depth0_missing_id, 0, "missing_id");
    case!(depth0_branch, 0, "branch");
    case!(depth0_bad_flag, 0, "bad_flag");
    case!(depth1_pinned, 1, "pinned");
    case!(depth1_generation, 1, "generation");
    case!(depth1_missing_generation, 1, "missing_generation");
    case!(depth1_revision, 1, "revision");
    case!(depth1_extra, 1, "extra");
    case!(depth1_extra_payload, 1, "extra_payload");
    case!(depth1_malformed, 1, "malformed");
    case!(depth1_first, 1, "first");
    case!(depth1_second, 1, "second");
    case!(depth1_read, 1, "read");
    case!(depth1_control, 1, "control");
    case!(depth1_detached, 1, "detached");
    case!(depth1_closed, 1, "closed");
    case!(depth1_profile, 1, "profile");
    case!(depth1_epoch, 1, "epoch");
    case!(depth1_blank, 1, "blank");
    case!(depth1_foreign, 1, "foreign");
    case!(depth1_missing_id, 1, "missing_id");
    case!(depth1_branch, 1, "branch");
    case!(depth1_bad_flag, 1, "bad_flag");
    case!(depth2_pinned, 2, "pinned");
    case!(depth2_generation, 2, "generation");
    case!(depth2_missing_generation, 2, "missing_generation");
    case!(depth2_revision, 2, "revision");
    case!(depth2_extra, 2, "extra");
    case!(depth2_extra_payload, 2, "extra_payload");
    case!(depth2_malformed, 2, "malformed");
    case!(depth2_first, 2, "first");
    case!(depth2_second, 2, "second");
    case!(depth2_read, 2, "read");
    case!(depth2_control, 2, "control");
    case!(depth2_detached, 2, "detached");
    case!(depth2_closed, 2, "closed");
    case!(depth2_profile, 2, "profile");
    case!(depth2_epoch, 2, "epoch");
    case!(depth2_blank, 2, "blank");
    case!(depth2_foreign, 2, "foreign");
    case!(depth2_missing_id, 2, "missing_id");
    case!(depth2_branch, 2, "branch");
    case!(depth2_bad_flag, 2, "bad_flag");
    case!(depth4_pinned, 4, "pinned");
    case!(depth4_generation, 4, "generation");
    case!(depth4_missing_generation, 4, "missing_generation");
    case!(depth4_revision, 4, "revision");
    case!(depth4_extra, 4, "extra");
    case!(depth4_extra_payload, 4, "extra_payload");
    case!(depth4_malformed, 4, "malformed");
    case!(depth4_first, 4, "first");
    case!(depth4_second, 4, "second");
    case!(depth4_read, 4, "read");
    case!(depth4_control, 4, "control");
    case!(depth4_detached, 4, "detached");
    case!(depth4_closed, 4, "closed");
    case!(depth4_profile, 4, "profile");
    case!(depth4_epoch, 4, "epoch");
    case!(depth4_blank, 4, "blank");
    case!(depth4_foreign, 4, "foreign");
    case!(depth4_missing_id, 4, "missing_id");
    case!(depth4_branch, 4, "branch");
    case!(depth4_bad_flag, 4, "bad_flag");
}

#[test]
fn independent_route_survives_delayed_retry() {
    let (db, mut h) = setup(1);
    let a = actor(&["read", "control"]);
    let first = delete_session(&db, 4, "work", &a, &request(), &mut h).unwrap();
    h.routes
        .entries
        .insert(route(), json!({"session_id":"replacement"}));
    assert_eq!(
        delete_session(&db, 4, "work", &a, &request(), &mut h).unwrap(),
        first
    );
    assert_eq!(h.routes.entries[&route()]["session_id"], "replacement");
    assert_eq!(h.evicted, [route()])
}
#[test]
fn other_methods_are_unchanged() {
    let (db, mut owner) = setup(0);
    let mut h = WithDeletion {
        host: &mut owner,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    for op in [
        "branch", "rename", "archive", "rewind", "reset", "model", "compress", "unknown",
    ] {
        assert_eq!(
            h.call(
                &actor(&["read", "control"]),
                "session.mutate",
                &json!({"operation":op})
            )
            .unwrap_err()
            .reason,
            "host_fallback"
        )
    }
    assert!(h.host.stages.is_empty())
}
mod evicted {
    use super::*;
    fn check(depth: usize, case: &str) {
        let (db, mut owner) = setup(depth);
        let mut h = WithDeletion {
            runtime: &db,
            epoch: 4,
            profile: "work",
            host: &mut owner,
        };
        let mut t = link();
        rpc(
            &mut t,
            &mut h,
            "session.resume",
            json!({"session_id":root()}),
        );
        let mut p = request();
        let first = rpc(&mut t, &mut h, "session.mutate", p.clone());
        assert_eq!(first["result"]["operation"], "delete", "{first}");
        h.host.stages.clear();
        let mut method = "session.mutate";
        match case {
            "request" => p["request_id"] = json!("other"),
            "session" => p["session_id"] = json!("foreign"),
            "revision" => p["expected_revision"] = json!(42),
            "generation" => p["expected_generation"] = json!(7),
            "payload" => p["payload"] = json!({}),
            "reset" => {
                p["operation"] = json!("reset");
                p["payload"] = json!({})
            }
            "read" => {
                method = "session.stats";
                p = json!({"session_id":root()})
            }
            "resume" => {
                method = "session.resume";
                p = json!({"session_id":root()})
            }
            "detached" => t = link(),
            _ => h.host.host.revoked = true,
        }
        let r = rpc(&mut t, &mut h, method, p);
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.host.stages.is_empty());
        assert_eq!(h.host.events.len(), 1);
        assert!(!db.has_mutation_receipt("owner", &root(), "other").unwrap());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_request, 0, "request");
    case!(depth0_session, 0, "session");
    case!(depth0_revision, 0, "revision");
    case!(depth0_payload, 0, "payload");
    case!(depth0_generation, 0, "generation");
    case!(depth0_reset, 0, "reset");
    case!(depth0_read, 0, "read");
    case!(depth0_resume, 0, "resume");
    case!(depth0_detached, 0, "detached");
    case!(depth0_revoked, 0, "revoked");
    case!(depth1_request, 1, "request");
    case!(depth1_session, 1, "session");
    case!(depth1_revision, 1, "revision");
    case!(depth1_payload, 1, "payload");
    case!(depth1_generation, 1, "generation");
    case!(depth1_reset, 1, "reset");
    case!(depth1_read, 1, "read");
    case!(depth1_resume, 1, "resume");
    case!(depth1_detached, 1, "detached");
    case!(depth1_revoked, 1, "revoked");
    case!(depth2_request, 2, "request");
    case!(depth2_session, 2, "session");
    case!(depth2_revision, 2, "revision");
    case!(depth2_payload, 2, "payload");
    case!(depth2_generation, 2, "generation");
    case!(depth2_reset, 2, "reset");
    case!(depth2_read, 2, "read");
    case!(depth2_resume, 2, "resume");
    case!(depth2_detached, 2, "detached");
    case!(depth2_revoked, 2, "revoked");
    case!(depth4_request, 4, "request");
    case!(depth4_session, 4, "session");
    case!(depth4_revision, 4, "revision");
    case!(depth4_payload, 4, "payload");
    case!(depth4_generation, 4, "generation");
    case!(depth4_reset, 4, "reset");
    case!(depth4_read, 4, "read");
    case!(depth4_resume, 4, "resume");
    case!(depth4_detached, 4, "detached");
    case!(depth4_revoked, 4, "revoked");
}

mod reasons {
    use super::*;
    use amateras_agent::persistence::authority::runtime::ResetRuntime;
    #[test]
    fn fences_are_not_reported_as_disk_failures() {
        for (case, reason) in [
            ("epoch", "stale_epoch"),
            ("revision", "revision_conflict"),
            ("generation", "stale_generation"),
            ("unknown", "unknown_execution"),
            ("active", "session_busy"),
        ] {
            let db = ready();
            if matches!(case, "active" | "unknown") {
                admit(
                    &db,
                    &root(),
                    if case == "active" {
                        "started"
                    } else {
                        "unknown"
                    },
                    None,
                )
            }
            let mut h = Owner::new(&db);
            let db = store(db);
            let mut p = request();
            if case == "revision" {
                p["expected_revision"] = json!(3)
            }
            if case == "generation" {
                p["expected_generation"] = json!(3)
            }
            let result = delete_session(
                &db,
                if case == "epoch" { 2 } else { 4 },
                "work",
                &actor(&["read", "control"]),
                &p,
                &mut h,
            );
            assert_eq!(result.unwrap_err().reason, reason);
            assert!(!db.retired_session(&root()).unwrap());
            assert!(h.events.is_empty())
        }
    }
    #[test]
    fn terminal_replay_retains_only_receipt_metadata() {
        use amateras_agent::persistence::authority::runtime::parse_mutation;
        let (db, mut h) = setup(0);
        let rename = parse_mutation("rename", &json!({"title":"private"})).unwrap();
        let replay = || {
            db.mutate(
                4,
                "owner",
                &root(),
                "rename",
                0,
                &rename,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        assert_eq!(replay().result["title"], "private");
        let mut p = request();
        p["expected_revision"] = json!(1);
        let r = delete_session(&db, 4, "work", &actor(&["read", "control"]), &p, &mut h).unwrap();
        assert_eq!(r["revision"], 2);
        let old = replay();
        assert!(old.replayed);
        assert_eq!(old.result["title"], Value::Null);
        assert_eq!(old.result["revision"], 1);
        assert_eq!(old.result["session_id"], root());
    }
    #[test]
    fn failed_receipt_insert_restores_history() {
        let db = ready();
        db.execute_batch("CREATE TRIGGER deny BEFORE INSERT ON state_meta WHEN NEW.key GLOB 'gateway.mutation.v1.*' BEGIN SELECT RAISE(IGNORE); END;").unwrap();
        let mut h = Owner::new(&db);
        let db = store(db);
        assert!(delete_session(
            &db,
            4,
            "work",
            &actor(&["read", "control"]),
            &request(),
            &mut h
        )
        .is_err());
        assert!(!db.retired_session(&root()).unwrap());
        assert!(db.reset_binding(4, "work", "owner", &root()).is_ok());
        assert!(h.stages.is_empty())
    }
}
