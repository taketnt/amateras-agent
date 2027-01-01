#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/reset.rs"]
pub mod reset;
use fixture::*;
use reset::*;
#[path = "transfer/branch_client.rs"]
pub mod client;
use amateras_agent::{
    agent::compaction::{
        context_accounting::UsageStore,
        prepared_compaction::{PreparedCompaction, SAVED_SUMMARY_KEY},
    },
    gateway::session_local_recovery::LocalRoutes,
    gateway::session_mutations::{reset_session, ResetOwner},
    persistence::authority::runtime::ResetRuntime,
    tui_gateway::method_ctx::WithReset,
};
use client::*;
#[derive(Default)]
struct Owner {
    host: Host,
    steps: Vec<String>,
    fail: Option<&'static str>,
    routes: LocalRoutes,
    prepared: PreparedCompaction,
    removed: std::cell::RefCell<Vec<String>>,
}
impl Owner {
    fn step(&mut self, label: &str) -> ControlResult<()> {
        self.steps.push(label.into());
        if self.fail == Some(label) {
            self.fail = None;
            return Err(AuthorityRefusal::new("storage_unavailable"));
        }
        Ok(())
    }
}
impl Handler for Owner {
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.call(a, m, p)
    }
}
impl UsageStore for Owner {
    fn get_model_config_value(&self, _: &str, _: &str) -> Result<Value, String> {
        Ok(Value::Null)
    }
    fn patch_model_config(&self, sid: &str, patch: Value) -> Result<(), String> {
        assert_eq!(patch.get(SAVED_SUMMARY_KEY), Some(&Value::Null));
        self.removed.borrow_mut().push(sid.into());
        Ok(())
    }
}
impl ResetOwner for Owner {
    fn authorize_reset(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.authorize_branch(a, s)
    }
    fn reset_committed(&mut self, s: &str, r: &Value) {
        assert_eq!(s, root());
        self.host.events.push(r.clone());
        self.steps.push("commit".into())
    }
    fn prepared_summary(&self, r: &str) -> Option<&PreparedCompaction> {
        assert_eq!(r, route());
        Some(&self.prepared)
    }
    fn summary_store(&mut self, s: &str) -> ControlResult<&dyn UsageStore> {
        self.step(if s == root() { "logical" } else { "physical" })?;
        Ok(self)
    }
    fn end_cached_session(&mut self, r: &str) -> ControlResult<()> {
        assert_eq!(r, route());
        self.step("boundary")
    }
    fn reset_routes(&mut self) -> ControlResult<&mut LocalRoutes> {
        self.step("publish")?;
        Ok(&mut self.routes)
    }
    fn publish_cold_cache(&mut self, s: &str) {
        assert_eq!(s, root());
        self.steps.push("cold".into())
    }
}
fn request(n: i64) -> Value {
    let mut p = params(json!({}));
    p["operation"] = json!("reset");
    p["request_id"] = json!(format!("request-{n}"));
    p["expected_revision"] = json!(n);
    p["expected_generation"] = json!(n);
    p
}
fn setup(depth: usize) -> SQLiteSessionRuntimeRepository {
    let db = ready();
    for i in 0..depth {
        compress(&db, &format!("segment-{i}"))
    }
    store(db)
}
fn submit(db: &SQLiteSessionRuntimeRepository, h: &mut Owner, n: i64) -> ControlResult {
    reset_session(db, 4, "work", &actor(&["read", "control"]), &request(n), h)
}
mod repair {
    use super::*;
    fn check(depth: usize, step: &'static str, n: i64) {
        let db = setup(depth);
        let mut host = Owner::default();
        for i in 0..n {
            submit(&db, &mut host, i).unwrap();
        }
        host.steps.clear();
        host.fail = Some(step);
        let first = submit(&db, &mut host, n);
        assert_eq!(first.is_ok(), step == "success", "{first:?}");
        let expected = host.host.events.last().unwrap().clone();
        assert_eq!(expected["execution_generation"], n + 1);
        let mut steps = vec!["commit"];
        if n > 0 || depth > 0 {
            steps.push("physical")
        }
        steps.extend(["logical", "boundary", "publish", "cold"]);
        let length = steps
            .iter()
            .position(|&v| v == step)
            .map_or(steps.len(), |i| i + 1);
        assert_eq!(host.steps, steps[..length]);
        host.steps.clear();
        assert_eq!(submit(&db, &mut host, n).unwrap(), expected);
        assert_eq!(host.steps, steps[1..]);
        assert_eq!(host.host.events.len(), n as usize + 1);
        let (g, b) = db.reset_binding(4, "work", "owner", &root()).unwrap();
        assert_eq!(g, n + 1);
        assert_eq!(b.lineage.len(), depth + n as usize + 2);
        assert_eq!(host.routes.entries[&route()], json!(b.entry));
        assert_eq!(host.routes.live[&root()]["execution_generation"], n + 1);
        assert_eq!(host.routes.revision[&root()], (n + 1) as u64);
        assert_eq!(host.removed.borrow().last(), Some(&root()));
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_logical_prior0, 0, "logical", 0);
    case!(depth0_logical_prior1, 0, "logical", 1);
    case!(depth0_logical_prior2, 0, "logical", 2);
    case!(depth0_boundary_prior0, 0, "boundary", 0);
    case!(depth0_boundary_prior1, 0, "boundary", 1);
    case!(depth0_boundary_prior2, 0, "boundary", 2);
    case!(depth0_publish_prior0, 0, "publish", 0);
    case!(depth0_publish_prior1, 0, "publish", 1);
    case!(depth0_publish_prior2, 0, "publish", 2);
    case!(depth0_success_prior0, 0, "success", 0);
    case!(depth0_success_prior1, 0, "success", 1);
    case!(depth0_success_prior2, 0, "success", 2);
    case!(depth1_logical_prior0, 1, "logical", 0);
    case!(depth1_logical_prior1, 1, "logical", 1);
    case!(depth1_logical_prior2, 1, "logical", 2);
    case!(depth1_boundary_prior0, 1, "boundary", 0);
    case!(depth1_boundary_prior1, 1, "boundary", 1);
    case!(depth1_boundary_prior2, 1, "boundary", 2);
    case!(depth1_publish_prior0, 1, "publish", 0);
    case!(depth1_publish_prior1, 1, "publish", 1);
    case!(depth1_publish_prior2, 1, "publish", 2);
    case!(depth1_success_prior0, 1, "success", 0);
    case!(depth1_success_prior1, 1, "success", 1);
    case!(depth1_success_prior2, 1, "success", 2);
    case!(depth2_logical_prior0, 2, "logical", 0);
    case!(depth2_logical_prior1, 2, "logical", 1);
    case!(depth2_logical_prior2, 2, "logical", 2);
    case!(depth2_boundary_prior0, 2, "boundary", 0);
    case!(depth2_boundary_prior1, 2, "boundary", 1);
    case!(depth2_boundary_prior2, 2, "boundary", 2);
    case!(depth2_publish_prior0, 2, "publish", 0);
    case!(depth2_publish_prior1, 2, "publish", 1);
    case!(depth2_publish_prior2, 2, "publish", 2);
    case!(depth2_success_prior0, 2, "success", 0);
    case!(depth2_success_prior1, 2, "success", 1);
    case!(depth2_success_prior2, 2, "success", 2);
    case!(depth4_logical_prior0, 4, "logical", 0);
    case!(depth4_logical_prior1, 4, "logical", 1);
    case!(depth4_logical_prior2, 4, "logical", 2);
    case!(depth4_boundary_prior0, 4, "boundary", 0);
    case!(depth4_boundary_prior1, 4, "boundary", 1);
    case!(depth4_boundary_prior2, 4, "boundary", 2);
    case!(depth4_publish_prior0, 4, "publish", 0);
    case!(depth4_publish_prior1, 4, "publish", 1);
    case!(depth4_publish_prior2, 4, "publish", 2);
    case!(depth4_success_prior0, 4, "success", 0);
    case!(depth4_success_prior1, 4, "success", 1);
    case!(depth4_success_prior2, 4, "success", 2);
}
mod access {
    use super::*;
    fn check(depth: usize, case: &str) {
        let db = setup(depth);
        let mut h = Owner::default();
        let mut p = request(0);
        let mut a = match case {
            "read" => actor(&["read"]),
            "control" => actor(&["control"]),
            "neither" => actor(&[]),
            _ => actor(&["read", "control"]),
        };
        match case {
            "detached" => {
                a.detach(&root());
            }
            "closed" => a.close(),
            "first" => h.host.deny_at = Some(1),
            "second" => h.host.deny_at = Some(2),
            "generation" => p["expected_generation"] = json!(1),
            "revision" => p["expected_revision"] = json!(1),
            "payload" => p["payload"] = json!({"session_id":"injected"}),
            "missing" => {
                p.as_object_mut().unwrap().remove("expected_generation");
            }
            "extra" => p["route"] = json!("fake"),
            "session" => p["session_id"] = json!("wrong"),
            "operation" => p["operation"] = json!("branch"),
            _ => {}
        }
        let r = reset_session(
            &db,
            if case == "epoch" { 3 } else { 4 },
            if case == "profile" { "other" } else { "work" },
            &a,
            &p,
            &mut h,
        );
        assert!(r.is_err(), "{r:?}");
        assert!(h.steps.is_empty());
        assert!(!db
            .has_mutation_receipt("owner", &root(), "request-0")
            .unwrap());
        assert_eq!(db.reset_binding(4, "work", "owner", &root()).unwrap().0, 0)
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_read, 0, "read");
    case!(depth0_control, 0, "control");
    case!(depth0_neither, 0, "neither");
    case!(depth0_detached, 0, "detached");
    case!(depth0_closed, 0, "closed");
    case!(depth0_profile, 0, "profile");
    case!(depth0_epoch, 0, "epoch");
    case!(depth0_first, 0, "first");
    case!(depth0_second, 0, "second");
    case!(depth0_generation, 0, "generation");
    case!(depth0_revision, 0, "revision");
    case!(depth0_payload, 0, "payload");
    case!(depth0_missing, 0, "missing");
    case!(depth0_extra, 0, "extra");
    case!(depth0_session, 0, "session");
    case!(depth0_operation, 0, "operation");
    case!(depth1_read, 1, "read");
    case!(depth1_control, 1, "control");
    case!(depth1_neither, 1, "neither");
    case!(depth1_detached, 1, "detached");
    case!(depth1_closed, 1, "closed");
    case!(depth1_profile, 1, "profile");
    case!(depth1_epoch, 1, "epoch");
    case!(depth1_first, 1, "first");
    case!(depth1_second, 1, "second");
    case!(depth1_generation, 1, "generation");
    case!(depth1_revision, 1, "revision");
    case!(depth1_payload, 1, "payload");
    case!(depth1_missing, 1, "missing");
    case!(depth1_extra, 1, "extra");
    case!(depth1_session, 1, "session");
    case!(depth1_operation, 1, "operation");
    case!(depth2_read, 2, "read");
    case!(depth2_control, 2, "control");
    case!(depth2_neither, 2, "neither");
    case!(depth2_detached, 2, "detached");
    case!(depth2_closed, 2, "closed");
    case!(depth2_profile, 2, "profile");
    case!(depth2_epoch, 2, "epoch");
    case!(depth2_first, 2, "first");
    case!(depth2_second, 2, "second");
    case!(depth2_generation, 2, "generation");
    case!(depth2_revision, 2, "revision");
    case!(depth2_payload, 2, "payload");
    case!(depth2_missing, 2, "missing");
    case!(depth2_extra, 2, "extra");
    case!(depth2_session, 2, "session");
    case!(depth2_operation, 2, "operation");
    case!(depth4_read, 4, "read");
    case!(depth4_control, 4, "control");
    case!(depth4_neither, 4, "neither");
    case!(depth4_detached, 4, "detached");
    case!(depth4_closed, 4, "closed");
    case!(depth4_profile, 4, "profile");
    case!(depth4_epoch, 4, "epoch");
    case!(depth4_first, 4, "first");
    case!(depth4_second, 4, "second");
    case!(depth4_generation, 4, "generation");
    case!(depth4_revision, 4, "revision");
    case!(depth4_payload, 4, "payload");
    case!(depth4_missing, 4, "missing");
    case!(depth4_extra, 4, "extra");
    case!(depth4_session, 4, "session");
    case!(depth4_operation, 4, "operation");
}
mod transport {
    use super::*;
    fn check(depth: usize, case: &str) {
        let db = setup(depth);
        let mut host = Owner::default();
        let mut t = link();
        let mut h = WithReset {
            host: &mut host,
            runtime: &db,
            epoch: 4,
            profile: "work",
        };
        let ready = rpc(
            &mut t,
            &mut h,
            "session.resume",
            json!({"session_id":root()}),
        );
        assert!(ready.get("result").is_some(), "{ready}");
        let mut p = request(0);
        let r = rpc(&mut t, &mut h, "session.mutate", p.clone());
        assert_eq!(r["result"]["revision"], 1, "{r}");
        match case {
            "delayed" => {
                let next = rpc(&mut t, &mut h, "session.mutate", request(1));
                assert_eq!(next["result"]["revision"], 2, "{next}")
            }
            "revoked" => h.host.host.revoked = true,
            "collision" => p["expected_revision"] = json!(1),
            "invalid" => p["request_id"] = json!(""),
            _ => {}
        }
        h.host.steps.clear();
        let again = rpc(&mut t, &mut h, "session.mutate", p);
        if matches!(case, "retry" | "delayed") {
            assert_eq!(r, again)
        } else {
            assert!(again.get("error").is_some(), "{again}")
        }
        assert_eq!(h.host.steps.is_empty(), case != "retry");
        assert_eq!(
            h.host.host.events.len(),
            if case == "delayed" { 2 } else { 1 }
        );
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_retry, 0, "retry");
    case!(depth0_delayed, 0, "delayed");
    case!(depth0_collision, 0, "collision");
    case!(depth0_revoked, 0, "revoked");
    case!(depth0_invalid, 0, "invalid");
    case!(depth1_retry, 1, "retry");
    case!(depth1_delayed, 1, "delayed");
    case!(depth1_collision, 1, "collision");
    case!(depth1_revoked, 1, "revoked");
    case!(depth1_invalid, 1, "invalid");
    case!(depth2_retry, 2, "retry");
    case!(depth2_delayed, 2, "delayed");
    case!(depth2_collision, 2, "collision");
    case!(depth2_revoked, 2, "revoked");
    case!(depth2_invalid, 2, "invalid");
    case!(depth4_retry, 4, "retry");
    case!(depth4_delayed, 4, "delayed");
    case!(depth4_collision, 4, "collision");
    case!(depth4_revoked, 4, "revoked");
    case!(depth4_invalid, 4, "invalid");
}

#[test]
fn other_requests_stay_with_the_host() {
    let db = setup(0);
    let mut host = Owner::default();
    let mut h = WithReset {
        host: &mut host,
        runtime: &db,
        epoch: 4,
        profile: "work",
    };
    for op in [
        "branch",
        "rewind",
        "archive",
        "sidebar",
        "delete",
        "compress",
        "workspace",
        "model",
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
        );
    }
    assert!(h.host.steps.is_empty())
}
mod routes {
    use super::*;
    fn check(depth: usize, case: &str) {
        let db = setup(depth);
        let mut host = Owner::default();
        submit(&db, &mut host, 0).unwrap();
        let (_, mut b) = db.reset_binding(4, "work", "owner", &root()).unwrap();
        let mut routes = LocalRoutes::default();
        if case != "cold" {
            let previous = &b.lineage[b.lineage.len() - 2].0;
            routes.entries.insert(
                route(),
                json!({"session_id":previous,"message_count":31,"old":true}),
            );
            let mut origin = b.entry["origin"].clone();
            origin["display_name"] = json!("live");
            routes.live.insert(root(),json!({"source":origin,"route":route(),"compression_count":7,"execution_generation":0,"subscribers":2}));
            routes.policies.insert(root(), json!({"restored":true}));
        }
        match case {
            "pending" => {
                routes.pending_policy.insert(root());
            }
            "foreign" => routes.entries.get_mut(&route()).unwrap()["session_id"] = json!("else"),
            "mounted" => routes.live.get_mut(&root()).unwrap()["history_mount"] = json!(true),
            "stale" => routes.live.get_mut(&root()).unwrap()["execution_generation"] = json!(3),
            "mismatch" => {
                routes.live.get_mut(&root()).unwrap()["source"]["user_id"] = json!("someone")
            }
            "different" => routes.live.get_mut(&root()).unwrap()["route"] = json!("wrong"),
            "missing" => {
                b.entry.remove("session_key");
            }
            "invalid" => {
                b.entry.insert("is_fresh_reset".into(), json!(false));
            }
            _ => {}
        }
        let before = (
            routes.entries.clone(),
            routes.live.clone(),
            routes.policies.clone(),
        );
        let result = routes.publish_reset(&b, 1);
        if !matches!(case, "cold" | "warm" | "recent") {
            assert!(result.is_err());
            assert_eq!(before, (routes.entries, routes.live, routes.policies));
            assert!(routes.revision.is_empty());
            return;
        }
        result.unwrap();
        assert_eq!(routes.live[&root()]["compression_count"], 0);
        assert!(routes.entries[&route()].get("old").is_none());
        if case != "cold" {
            assert_eq!(routes.entries[&route()]["origin"]["display_name"], "live");
            assert_eq!(routes.live[&root()]["subscribers"], 2);
            assert_eq!(routes.policies[&root()]["restored"], true)
        }
        if case == "recent" {
            routes.entries.get_mut(&route()).unwrap()["message_count"] = json!(4);
            routes.live.get_mut(&root()).unwrap()["compression_count"] = json!(1);
            routes.publish_reset(&b, 1).unwrap();
            assert_eq!(routes.entries[&route()]["message_count"], 4);
            assert_eq!(routes.live[&root()]["compression_count"], 1);
            assert_eq!(routes.revision[&root()], 1)
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_cold, 0, "cold");
    case!(depth0_warm, 0, "warm");
    case!(depth0_recent, 0, "recent");
    case!(depth0_pending, 0, "pending");
    case!(depth0_foreign, 0, "foreign");
    case!(depth0_mounted, 0, "mounted");
    case!(depth0_stale, 0, "stale");
    case!(depth0_mismatch, 0, "mismatch");
    case!(depth0_different, 0, "different");
    case!(depth0_missing, 0, "missing");
    case!(depth0_invalid, 0, "invalid");
    case!(depth1_cold, 1, "cold");
    case!(depth1_warm, 1, "warm");
    case!(depth1_recent, 1, "recent");
    case!(depth1_pending, 1, "pending");
    case!(depth1_foreign, 1, "foreign");
    case!(depth1_mounted, 1, "mounted");
    case!(depth1_stale, 1, "stale");
    case!(depth1_mismatch, 1, "mismatch");
    case!(depth1_different, 1, "different");
    case!(depth1_missing, 1, "missing");
    case!(depth1_invalid, 1, "invalid");
    case!(depth2_cold, 2, "cold");
    case!(depth2_warm, 2, "warm");
    case!(depth2_recent, 2, "recent");
    case!(depth2_pending, 2, "pending");
    case!(depth2_foreign, 2, "foreign");
    case!(depth2_mounted, 2, "mounted");
    case!(depth2_stale, 2, "stale");
    case!(depth2_mismatch, 2, "mismatch");
    case!(depth2_different, 2, "different");
    case!(depth2_missing, 2, "missing");
    case!(depth2_invalid, 2, "invalid");
    case!(depth4_cold, 4, "cold");
    case!(depth4_warm, 4, "warm");
    case!(depth4_recent, 4, "recent");
    case!(depth4_pending, 4, "pending");
    case!(depth4_foreign, 4, "foreign");
    case!(depth4_mounted, 4, "mounted");
    case!(depth4_stale, 4, "stale");
    case!(depth4_mismatch, 4, "mismatch");
    case!(depth4_different, 4, "different");
    case!(depth4_missing, 4, "missing");
    case!(depth4_invalid, 4, "invalid");
}

#[test]
fn invalid_origin_fails_before_receipt() {
    for key in ["platform", "user_id", "chat_id"] {
        let db = ready();
        let mut v = saved(&db);
        v["entry"]["origin"][key] = json!("else");
        save(&db, &v);
        let store = store(db);
        let mut h = Owner::default();
        assert!(submit(&store, &mut h, 0).is_err());
        assert!(h.steps.is_empty());
        assert!(!store
            .has_mutation_receipt("owner", &root(), "request-0")
            .unwrap())
    }
}
