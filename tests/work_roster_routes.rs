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
use client::{actor, link, rpc, AuthorityConnection, Handler};
use fixture::{json, root};
use jobs::{row, Work};
use support::*;
#[test]
fn durable_owner_wins_over_route() {
    let mut f = setup();
    f.insert("other", "other-key", 2);
    f.job("other", ROUTE);
    assert_eq!(f.only()["session_id"], "other");
}
#[test]
fn absent_id_never_reassigned() {
    let mut f = setup();
    f.job("missing", ROUTE);
    f.job(" ", ROUTE);
    f.empty();
}
#[test]
fn denied_id_never_reassigned() {
    let mut f = setup();
    f.insert("blocked", "other", 2);
    f.access.denied.push("blocked".into());
    f.job("blocked", ROUTE);
    f.empty();
}
#[test]
fn foreign_stored_profile_excluded() {
    let mut f = setup();
    f.sql("UPDATE sessions SET profile_name='other'");
    f.source.records.push(task("a"));
    f.job(&root(), "");
    f.job("", ROUTE);
    f.empty();
    assert_eq!(f.access.checks.get(), 0);
}
#[test]
fn missing_profile_stamp_in_owned_store() {
    let mut f = setup();
    f.sql("UPDATE sessions SET profile_name=NULL");
    f.job("", ROUTE);
    assert_eq!(f.only()["session_id"], root());
}
#[test]
fn route_only_background() {
    let mut f = setup();
    f.job("", ROUTE);
    f.job("", ROUTE);
    assert_eq!(
        f.only(),
        json!({"session_id":root(),"subagents":0,"background":2,"tasks":[]})
    );
}
#[test]
fn mixed_children_processes_sorted_and_filtered() {
    let mut f = setup();
    f.insert("aaa", "x", 2);
    f.insert("bbb", "y", 3);
    f.access.denied.push("bbb".into());
    for id in ["aaa", "bbb", "missing"] {
        let mut r = task(id);
        r["owner_agent_session_id"] = json!(id);
        f.source.records.push(r);
        f.job(id, "");
    }
    f.job("", ROUTE);
    let rows = f.sessions();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["session_id"] == "aaa")
        .unwrap();
    assert_eq!(row["subagents"], 1);
    assert_eq!(row["background"], 1);
    assert!(!rows.to_string().contains("bbb"));
    assert!(!rows.to_string().contains("missing"));
}
#[test]
fn route_needs_matching_source() {
    let mut f = setup();
    f.sql("UPDATE sessions SET source='wrong'");
    f.job("", ROUTE);
    f.empty();
}
#[test]
fn no_partial_route_match() {
    let mut f = setup();
    f.job("", &format!("{ROUTE}:thread"));
    f.job("", "agent:work:chat:dm");
    f.empty();
}
#[test]
fn malformed_and_foreign_routes_skip_store() {
    let mut f = setup();
    for key in [
        "",
        "room:work:chat",
        "agent::chat",
        "agent:other:chat",
        "agent:work",
        "agent:work::x",
        "agent:work:chat\n",
        "agent:main:chat",
        "agent:main~:chat",
    ] {
        f.job("", key);
    }
    f.empty();
    assert_eq!(f.source.reads.get(), 0);
}
#[test]
fn legacy_route_accepted_only_in_sole_profile() {
    let mut f = setup();
    f.sql("UPDATE sessions SET session_key='agent:main:chat'");
    f.job("", "agent:main:chat");
    f.empty();
    f.source.current.sole = true;
    assert_eq!(f.only()["background"], 1);
}
#[test]
fn main_named_profile_is_distinct_from_default() {
    for (profile, ns) in [("main", "main~"), ("default", "main")] {
        let mut f = setup();
        f.source.current.profile = profile.into();
        f.sql("UPDATE sessions SET profile_name=NULL,session_key='agent:main:chat'");
        f.insert("named", "agent:main~:chat", 2);
        f.sql("UPDATE sessions SET profile_name=NULL");
        f.job("", "agent:main:chat");
        f.job("", "agent:main~:chat");
        let a = AuthorityConnection::new(
            profile,
            "inst",
            &json!({"user_id":"owner","capabilities":["session:read"]}),
            false,
        )
        .unwrap();
        let r = f.mount().work_roster(&a, &json!({})).unwrap();
        assert_eq!(r["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(
            r["sessions"][0]["session_id"],
            if ns == "main" { root() } else { "named".into() }
        );
    }
}
#[test]
fn populated_beats_new_empty_session() {
    let mut f = setup();
    f.insert("new", ROUTE, 2);
    f.sql("UPDATE sessions SET row_count=1 WHERE id!='new'");
    f.job("", ROUTE);
    assert_eq!(f.only()["session_id"], root());
}
#[test]
fn messages_count_even_with_lagging_totals() {
    let mut f = setup();
    f.insert("new", ROUTE, 2);
    f.sql("INSERT INTO messages SELECT id FROM sessions WHERE id!='new'");
    f.job("", ROUTE);
    assert_eq!(f.only()["session_id"], root());
}
#[test]
fn latest_activity_breaks_tie() {
    let mut f = setup();
    f.insert("recent", ROUTE, 2);
    f.job("", ROUTE);
    assert_eq!(f.only()["session_id"], "recent");
    f.sql("UPDATE sessions SET last_activity_at=4 WHERE id!='recent'");
    assert_eq!(f.only()["session_id"], root());
}
#[test]
fn no_fallback_when_latest_is_private() {
    let mut f = setup();
    f.insert("recent", ROUTE, 2);
    f.access.denied.push("recent".into());
    f.job("", ROUTE);
    f.empty();
}
#[test]
fn delegated_session_is_not_the_peer() {
    let mut f = setup();
    f.insert("child", ROUTE, 2);
    f.sql(
        "UPDATE sessions SET model_config=json_object('_delegate_from','parent') WHERE id='child'",
    );
    f.job("", ROUTE);
    assert_eq!(f.only()["session_id"], root());
}
#[test]
fn reset_barriers_block_old_peers() {
    for reason in [
        "session_reset",
        "session_switch",
        "idle",
        "daily",
        "suspended",
        "resume_pending_expired",
    ] {
        let mut f = setup();
        f.insert("barrier", ROUTE, 2);
        f.source
            .db
            .execute(
                "UPDATE sessions SET ended_at=3,end_reason=? WHERE id='barrier'",
                [reason],
            )
            .unwrap();
        f.job("", ROUTE);
        f.empty();
        f.insert("fresh", ROUTE, 4);
        assert_eq!(f.only()["session_id"], "fresh");
    }
}
#[test]
fn recoverable_end_reasons() {
    for reason in [
        "agent_close",
        "ws_orphan_reap",
        "superseded_by_resume",
        "startup_orphan_reap",
    ] {
        let mut f = setup();
        f.source
            .db
            .execute("UPDATE sessions SET ended_at=2,end_reason=?", [reason])
            .unwrap();
        f.job("", ROUTE);
        assert_eq!(f.only()["session_id"], root());
    }
}
#[test]
fn completed_handoff_eligible() {
    let mut f = setup();
    f.sql("UPDATE sessions SET ended_at=3,end_reason='done'");
    f.job("", ROUTE);
    f.empty();
    f.sql("UPDATE sessions SET handoff_state='completed'");
    assert_eq!(f.only()["session_id"], root());
}
#[test]
fn broken_lookup_discards_all_rows() {
    let mut f = setup();
    f.source.records.push(task("a"));
    f.job("", ROUTE);
    f.sql("DROP TABLE messages");
    f.failure("storage_unavailable");
    assert!(f.source.db.is_autocommit());
}
#[test]
fn read_does_not_commit_caller_transaction() {
    let mut f = setup();
    f.sql("BEGIN");
    f.insert("pending", ROUTE, 5);
    f.job("", ROUTE);
    assert_eq!(f.only()["session_id"], "pending");
    assert!(!f.source.db.is_autocommit());
    f.sql("ROLLBACK");
    assert_eq!(f.only()["session_id"], root());
}
#[test]
fn reads_on_query_only_store() {
    let mut f = setup();
    f.sql("PRAGMA query_only=ON");
    f.job("", ROUTE);
    assert_eq!(f.only()["background"], 1);
}
#[test]
fn process_conflict_refused() {
    let mut w = LiveWork::default();
    w.process("p", 1, "a", "b").unwrap();
    assert!(w.process("p", 2, "a", "b").is_err());
    assert!(w.process("p", 1, "other", "b").is_err());
    assert!(w.process("", 1, "a", "b").is_err());
    assert!(w.process("p", 0, "a", "b").is_err());
}
#[test]
fn authorized_checkpoint_snapshot_deduplicates_and_skips_exited() {
    let mut f = setup();
    let mut work = Work::new(
        0,
        vec![
            row("proc_1234", &root(), ROUTE, false),
            row("proc_1235", &root(), ROUTE, true),
        ],
        "",
    );
    let mut snapshot = LiveWork::default();
    for _ in 0..2 {
        snapshot.collect(&mut work.reg, &work.caller).unwrap();
    }
    f.source.prepared = Some(snapshot);
    let r = f.only();
    assert_eq!(r["background"], 1);
    assert!(!r.to_string().contains("proc_"));
    assert!(!r.to_string().contains("secret"));
    assert!(work.log.borrow().is_empty());
}
#[test]
fn process_policy_refusal_propagates() {
    let mut work = Work::new(0, vec![], "list");
    let mut w = LiveWork::default();
    assert_eq!(
        w.collect(&mut work.reg, &work.caller).unwrap_err().reason,
        "permission_denied"
    );
}
#[test]
fn bound_registry_end_to_end() {
    let mut f = setup();
    let mut work = Work::new(0, vec![row("proc_1234", &root(), ROUTE, false)], "");
    work.owner.records.push(task("x"));
    let stamp = &f.source.current;
    let mut source = Registries {
        bound: stamp,
        current: || Ok(stamp.clone()),
        db: &f.source.db,
        jobs: &work.owner,
        processes: &mut work.reg,
        callers: std::slice::from_ref(&work.caller),
    };
    let mut h = WithRoster {
        host: &mut f.access,
        source: &mut source,
    };
    let v = rpc(&mut link(), &mut h, METHOD, json!({}));
    assert_eq!(v["result"]["sessions"][0]["background"], 1, "{v}");
    assert_eq!(v["result"]["sessions"][0]["subagents"], 1);
    assert!(work.owner.events.is_empty() && work.log.borrow().is_empty());
}
#[test]
fn registry_stamp_must_match_before_capture() {
    let mut f = setup();
    let mut work = Work::new(0, vec![], "list");
    let stamp = &f.source.current;
    let mut source = Registries {
        bound: stamp,
        current: || {
            let mut s = stamp.clone();
            s.generation += 1;
            Ok(s)
        },
        db: &f.source.db,
        jobs: &work.owner,
        processes: &mut work.reg,
        callers: &[],
    };
    let mut h = WithRoster {
        host: &mut f.access,
        source: &mut source,
    };
    assert!(h.work_roster(&actor(&["read"]), &json!({})).is_err());
}
