#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/jobs.rs"]
pub mod jobs;
#[path = "transfer/reset.rs"]
pub mod reset;
#[path = "transfer/work_roster.rs"]
pub mod support;
use client::{actor, link, rpc, Handler, Host};
use fixture::{json, root};
use support::*;
#[test]
fn no_open_chat_required() {
    let mut f = setup();
    f.source.records.push(task("agent"));
    let mut t = link();
    let r = rpc(&mut t, &mut f.mount(), METHOD, json!({"profile":"work"}));
    assert_eq!(
        r["result"],
        json!({"sessions":[{"session_id":root(),"subagents":1,"background":0,"tasks":[{"subagent_id":"agent","goal":"短い説明","status":"running","started_at":4}]}]})
    );
    assert!(!r.to_string().contains("private"));
}
#[test]
fn unmounted_does_not_use_generic_handler() {
    let r = rpc(&mut link(), &mut Host::default(), METHOD, json!({}));
    assert_eq!(r["error"]["message"], "unknown_method", "{r}");
}
#[test]
fn foreign_profile_rejected_before_capture() {
    let mut f = setup();
    let v = f.send(json!({"profile":"other"}));
    assert_eq!(v["error"]["message"], "profile_mismatch");
    assert_eq!(f.source.captures, 0);
}
#[test]
fn supplied_identity_and_session_rejected() {
    let mut f = setup();
    for k in [
        "subject",
        "session_id",
        "generation",
        "home",
        "sole",
        "owner_profile_home",
        "route",
        "tasks",
    ] {
        let mut p = json!({});
        p[k] = json!("x");
        assert!(f.send(p).get("error").is_some());
    }
    assert_eq!(f.source.checks.get(), 0);
}
#[test]
fn missing_read_capability() {
    let mut f = setup();
    assert!(f
        .mount()
        .work_roster(&actor(&["control"]), &json!({}))
        .is_err());
    assert_eq!(f.source.captures, 0);
}
#[test]
fn closed_actor_cannot_reuse_mount() {
    let mut f = setup();
    let mut a = actor(&["read"]);
    a.close();
    assert!(f.mount().work_roster(&a, &json!({})).is_err());
    assert_eq!(f.source.captures, 0);
}
#[test]
fn stamp_mismatch() {
    for k in ["profile", "subject", "home"] {
        let mut f = setup();
        match k {
            "profile" => f.source.current.profile = "other".into(),
            "subject" => f.source.current.subject = "other".into(),
            _ => f.source.current.home.clear(),
        }
        f.failure("permission_denied");
        assert_eq!(f.source.captures, 0);
    }
}
#[test]
fn replaced_while_capturing() {
    let mut f = setup();
    f.source.records.push(task("x"));
    f.source.replace_at = 2;
    f.failure("permission_denied");
    assert_eq!(f.source.reads.get(), 0);
}
#[test]
fn replaced_while_reading() {
    let mut f = setup();
    f.source.records.push(task("x"));
    f.source.replace_at = 3;
    f.failure("permission_denied");
    assert_eq!(f.source.reads.get(), 1);
}
#[test]
fn owner_revoked_before_reply() {
    let mut f = setup();
    f.source.records.push(task("x"));
    f.access.revoke_at = 2;
    f.failure("permission_denied");
}
#[test]
fn no_work_no_storage() {
    let mut f = setup();
    f.sql("DROP TABLE sessions");
    f.empty();
    assert_eq!(f.source.reads.get(), 0);
}
#[test]
fn missing_store_is_empty() {
    let mut f = setup();
    f.source.records.push(task("x"));
    f.source.missing = true;
    f.empty();
    assert_eq!(f.source.reads.get(), 1);
}
#[test]
fn registry_error_propagates() {
    let mut f = setup();
    f.source.fail = true;
    f.failure("storage_unavailable");
    assert_eq!(f.source.reads.get(), 0);
}
#[test]
fn invalid_home_or_owner_ignored() {
    let mut f = setup();
    for k in [
        "owner_profile_home",
        "owner_agent_session_id",
        "subagent_id",
        "status",
    ] {
        for val in [json!(""), json!(null), json!(false), json!("bad\nname")] {
            let mut t = task(k);
            t[k] = val;
            f.source.records.push(t);
        }
    }
    f.empty();
    assert_eq!(f.source.reads.get(), 0);
}
#[test]
fn only_top_level() {
    let mut f = setup();
    for depth in [json!(1), json!(-1), json!("0"), json!(true)] {
        let mut t = task("hidden");
        t["depth"] = depth;
        f.source.records.push(t);
    }
    let mut t = task("visible");
    t.as_object_mut().unwrap().remove("depth");
    f.source.records.push(t);
    assert_eq!(f.only()["subagents"], 1);
}
#[test]
fn no_cross_home_id_collision() {
    let mut f = setup();
    let mut t = task("a");
    t["owner_profile_home"] = json!("foreign");
    t["goal_preview"] = json!("private");
    f.source.records.push(t);
    f.empty();
    assert_eq!(f.source.reads.get(), 0);
    f.source.records.push(task("a"));
    let row = f.only();
    assert_eq!(row["subagents"], 1);
    assert!(!row.to_string().contains("private"));
}
#[test]
fn duplicate_child_id_fails_closed() {
    let mut f = setup();
    f.source.records = vec![task("x"), task("x")];
    f.failure("stale_parent");
}
#[test]
fn no_fallback_to_full_goal() {
    let mut f = setup();
    let mut t = task("x");
    t["goal_preview"] = json!(null);
    f.source.records.push(t);
    assert_eq!(f.only()["tasks"][0]["goal"], "");
}
#[test]
fn bounded_unicode_preview() {
    let mut f = setup();
    let mut t = task("x");
    t["goal_preview"] = json!("語".repeat(400));
    f.source.records.push(t);
    let row = f.only();
    let goal = row["tasks"][0]["goal"].as_str().unwrap();
    assert_eq!(goal.chars().count(), 220);
    assert!(goal.ends_with('…'));
}
#[test]
fn diagnostic_masking() {
    let mut f = setup();
    let mut t = task("x");
    t["goal_preview"] = json!("Authorization: Bearer abcdefghijklmnop");
    f.source.records.push(t);
    assert!(!f.only().to_string().contains("abcdefghijklmnop"));
}
#[test]
fn sort_by_time_then_id_queued_last() {
    let mut f = setup();
    for (name, time, status) in [
        ("z", json!(3), "running"),
        ("y", json!(3.0), "running"),
        ("c", json!(1.25), "running"),
        ("b", json!(0), "queued"),
        ("a", json!("yesterday"), "running"),
    ] {
        let mut t = task(name);
        t["started_at"] = time;
        t["status"] = json!(status);
        f.source.records.push(t);
    }
    let row = f.only();
    let tasks = row["tasks"].as_array().unwrap();
    assert_eq!(
        tasks
            .iter()
            .map(|t| t["subagent_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["c", "y", "z", "a", "b"]
    );
    assert!(tasks[3]["started_at"].is_null() && tasks[4]["started_at"].is_null());
}
#[test]
fn invalid_status_refuses_partial_reply() {
    let mut f = setup();
    let mut t = task("x");
    t["status"] = json!("unknown");
    f.source.records = vec![t, task("a")];
    f.failure("stale_parent");
}
#[test]
fn repeat_requests_refresh_snapshot() {
    let mut f = setup();
    f.source.records.push(task("a"));
    assert_eq!(f.only()["subagents"], 1);
    f.source.records.clear();
    f.empty();
    assert_eq!(f.source.captures, 2);
}
#[test]
fn batch_checks_owner_once_and_rechecks_output() {
    let mut f = setup();
    for n in 0..100 {
        f.source.records.push(task(&format!("a{n}")));
        f.job(&root(), ROUTE);
    }
    let row = f.only();
    assert_eq!(row["background"], 100);
    assert_eq!(row["subagents"], 100);
    assert_eq!(f.access.checks.get(), 2);
}
