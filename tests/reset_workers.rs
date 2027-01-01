#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/reset.rs"]
pub mod reset;
use amateras_agent::persistence::sqlite::workers::_runtime_workers::{
    DETACHED_HOLD_PREFIX, DETACHED_RECORD_PREFIX,
};
use fixture::*;
use reset::*;
fn worker(db: &Connection, id: &str, sid: &str, status: &str) {
    db.execute("INSERT INTO worker_executions(execution_id,session_id,kind,owner_epoch,generation,status,adoption_digest) VALUES(?,?,'compute',4,0,?,'hash')",params![id,sid,status]).unwrap();
    for (seq, p) in [
        (1, json!({"messages":[1]})),
        (2, json!({"session":{"id":sid}})),
        (3, json!({"outcome":"kept"})),
    ] {
        db.execute(
            "INSERT INTO worker_receipts VALUES(?,?,'hash',?)",
            params![id, seq, p.to_string()],
        )
        .unwrap();
    }
    for prefix in [DETACHED_RECORD_PREFIX, DETACHED_HOLD_PREFIX] {
        db.execute(
            "INSERT INTO state_meta VALUES(?,'{}')",
            [format!("{prefix}{id}")],
        )
        .unwrap();
    }
}
fn inspect(db: &Connection, id: &str, status: &str, retired: bool) {
    let state: String = db
        .query_row(
            "SELECT status FROM worker_executions WHERE execution_id=?",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, if retired { "terminal" } else { status });
    let n:i64=db.query_row("SELECT count(*) FROM worker_receipts WHERE execution_id=? AND json_extract(result_json,'$.retired')=1",[id],|r|r.get(0)).unwrap();
    assert_eq!(n, if retired { 2 } else { 0 });
    assert_eq!(db.query_row("SELECT json_extract(result_json,'$.outcome') FROM worker_receipts WHERE execution_id=? AND sequence=3",[id],|r|r.get::<_,String>(0)).unwrap(),"kept");
    for prefix in [DETACHED_RECORD_PREFIX, DETACHED_HOLD_PREFIX] {
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM state_meta WHERE key=?",
                [format!("{prefix}{id}")],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            i64::from(!retired)
        );
    }
}
mod fences {
    use super::*;
    fn check(position: &str, status: &str, kind: &str, admission: &str) {
        let mut db = ready();
        compress(&db, "middle");
        compress(&db, "tip");
        let original = saved(&db);
        let owner = root();
        let sid = if position == "root" { &owner } else { position };
        let id = if kind == "linked" {
            "admission-worker:claim"
        } else {
            "detached"
        };
        worker(&db, id, sid, status);
        if admission != "none" {
            admit(&db, "tip", admission, None)
        }
        let res = issue(&mut db, 0);
        let detachable = kind == "detached" && status == "unknown";
        let accepted =
            (status == "terminal" || detachable) && !matches!(admission, "started" | "unknown");
        assert_eq!(res.is_ok(), accepted, "{res:?}");
        inspect(&db, id, status, accepted && detachable);
        if accepted {
            let result = res.unwrap();
            assert_eq!(result["result"]["previous_target_session_id"], "tip");
            assert_eq!(result["result"]["execution_generation"], 1);
            assert_eq!(count(&db, "SELECT count(*) FROM sessions"), 4);
            assert_eq!(issue(&mut db, 0).unwrap()["result"], result["result"]);
        } else {
            assert_eq!(saved(&db), original);
            assert_eq!(routed(&db), original["entry"]);
            assert_eq!(count(&db, "SELECT count(*) FROM sessions"), 3);
            assert_eq!(
                count(
                    &db,
                    "SELECT sum(runtime_generation+runtime_revision) FROM sessions"
                ),
                0
            );
        }
        if admission != "none" {
            assert_eq!(
                db.query_row("SELECT status FROM session_admissions", [], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                admission
            )
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(
        root_registered_linked_none,
        "root",
        "registered",
        "linked",
        "none"
    );
    case!(
        root_registered_linked_queued,
        "root",
        "registered",
        "linked",
        "queued"
    );
    case!(
        root_registered_linked_started,
        "root",
        "registered",
        "linked",
        "started"
    );
    case!(
        root_registered_linked_terminal,
        "root",
        "registered",
        "linked",
        "terminal"
    );
    case!(
        root_registered_linked_unknown,
        "root",
        "registered",
        "linked",
        "unknown"
    );
    case!(
        root_registered_detached_none,
        "root",
        "registered",
        "detached",
        "none"
    );
    case!(
        root_registered_detached_queued,
        "root",
        "registered",
        "detached",
        "queued"
    );
    case!(
        root_registered_detached_started,
        "root",
        "registered",
        "detached",
        "started"
    );
    case!(
        root_registered_detached_terminal,
        "root",
        "registered",
        "detached",
        "terminal"
    );
    case!(
        root_registered_detached_unknown,
        "root",
        "registered",
        "detached",
        "unknown"
    );
    case!(
        root_running_linked_none,
        "root",
        "running",
        "linked",
        "none"
    );
    case!(
        root_running_linked_queued,
        "root",
        "running",
        "linked",
        "queued"
    );
    case!(
        root_running_linked_started,
        "root",
        "running",
        "linked",
        "started"
    );
    case!(
        root_running_linked_terminal,
        "root",
        "running",
        "linked",
        "terminal"
    );
    case!(
        root_running_linked_unknown,
        "root",
        "running",
        "linked",
        "unknown"
    );
    case!(
        root_running_detached_none,
        "root",
        "running",
        "detached",
        "none"
    );
    case!(
        root_running_detached_queued,
        "root",
        "running",
        "detached",
        "queued"
    );
    case!(
        root_running_detached_started,
        "root",
        "running",
        "detached",
        "started"
    );
    case!(
        root_running_detached_terminal,
        "root",
        "running",
        "detached",
        "terminal"
    );
    case!(
        root_running_detached_unknown,
        "root",
        "running",
        "detached",
        "unknown"
    );
    case!(
        root_terminal_linked_none,
        "root",
        "terminal",
        "linked",
        "none"
    );
    case!(
        root_terminal_linked_queued,
        "root",
        "terminal",
        "linked",
        "queued"
    );
    case!(
        root_terminal_linked_started,
        "root",
        "terminal",
        "linked",
        "started"
    );
    case!(
        root_terminal_linked_terminal,
        "root",
        "terminal",
        "linked",
        "terminal"
    );
    case!(
        root_terminal_linked_unknown,
        "root",
        "terminal",
        "linked",
        "unknown"
    );
    case!(
        root_terminal_detached_none,
        "root",
        "terminal",
        "detached",
        "none"
    );
    case!(
        root_terminal_detached_queued,
        "root",
        "terminal",
        "detached",
        "queued"
    );
    case!(
        root_terminal_detached_started,
        "root",
        "terminal",
        "detached",
        "started"
    );
    case!(
        root_terminal_detached_terminal,
        "root",
        "terminal",
        "detached",
        "terminal"
    );
    case!(
        root_terminal_detached_unknown,
        "root",
        "terminal",
        "detached",
        "unknown"
    );
    case!(
        root_unknown_linked_none,
        "root",
        "unknown",
        "linked",
        "none"
    );
    case!(
        root_unknown_linked_queued,
        "root",
        "unknown",
        "linked",
        "queued"
    );
    case!(
        root_unknown_linked_started,
        "root",
        "unknown",
        "linked",
        "started"
    );
    case!(
        root_unknown_linked_terminal,
        "root",
        "unknown",
        "linked",
        "terminal"
    );
    case!(
        root_unknown_linked_unknown,
        "root",
        "unknown",
        "linked",
        "unknown"
    );
    case!(
        root_unknown_detached_none,
        "root",
        "unknown",
        "detached",
        "none"
    );
    case!(
        root_unknown_detached_queued,
        "root",
        "unknown",
        "detached",
        "queued"
    );
    case!(
        root_unknown_detached_started,
        "root",
        "unknown",
        "detached",
        "started"
    );
    case!(
        root_unknown_detached_terminal,
        "root",
        "unknown",
        "detached",
        "terminal"
    );
    case!(
        root_unknown_detached_unknown,
        "root",
        "unknown",
        "detached",
        "unknown"
    );
    case!(
        middle_registered_linked_none,
        "middle",
        "registered",
        "linked",
        "none"
    );
    case!(
        middle_registered_linked_queued,
        "middle",
        "registered",
        "linked",
        "queued"
    );
    case!(
        middle_registered_linked_started,
        "middle",
        "registered",
        "linked",
        "started"
    );
    case!(
        middle_registered_linked_terminal,
        "middle",
        "registered",
        "linked",
        "terminal"
    );
    case!(
        middle_registered_linked_unknown,
        "middle",
        "registered",
        "linked",
        "unknown"
    );
    case!(
        middle_registered_detached_none,
        "middle",
        "registered",
        "detached",
        "none"
    );
    case!(
        middle_registered_detached_queued,
        "middle",
        "registered",
        "detached",
        "queued"
    );
    case!(
        middle_registered_detached_started,
        "middle",
        "registered",
        "detached",
        "started"
    );
    case!(
        middle_registered_detached_terminal,
        "middle",
        "registered",
        "detached",
        "terminal"
    );
    case!(
        middle_registered_detached_unknown,
        "middle",
        "registered",
        "detached",
        "unknown"
    );
    case!(
        middle_running_linked_none,
        "middle",
        "running",
        "linked",
        "none"
    );
    case!(
        middle_running_linked_queued,
        "middle",
        "running",
        "linked",
        "queued"
    );
    case!(
        middle_running_linked_started,
        "middle",
        "running",
        "linked",
        "started"
    );
    case!(
        middle_running_linked_terminal,
        "middle",
        "running",
        "linked",
        "terminal"
    );
    case!(
        middle_running_linked_unknown,
        "middle",
        "running",
        "linked",
        "unknown"
    );
    case!(
        middle_running_detached_none,
        "middle",
        "running",
        "detached",
        "none"
    );
    case!(
        middle_running_detached_queued,
        "middle",
        "running",
        "detached",
        "queued"
    );
    case!(
        middle_running_detached_started,
        "middle",
        "running",
        "detached",
        "started"
    );
    case!(
        middle_running_detached_terminal,
        "middle",
        "running",
        "detached",
        "terminal"
    );
    case!(
        middle_running_detached_unknown,
        "middle",
        "running",
        "detached",
        "unknown"
    );
    case!(
        middle_terminal_linked_none,
        "middle",
        "terminal",
        "linked",
        "none"
    );
    case!(
        middle_terminal_linked_queued,
        "middle",
        "terminal",
        "linked",
        "queued"
    );
    case!(
        middle_terminal_linked_started,
        "middle",
        "terminal",
        "linked",
        "started"
    );
    case!(
        middle_terminal_linked_terminal,
        "middle",
        "terminal",
        "linked",
        "terminal"
    );
    case!(
        middle_terminal_linked_unknown,
        "middle",
        "terminal",
        "linked",
        "unknown"
    );
    case!(
        middle_terminal_detached_none,
        "middle",
        "terminal",
        "detached",
        "none"
    );
    case!(
        middle_terminal_detached_queued,
        "middle",
        "terminal",
        "detached",
        "queued"
    );
    case!(
        middle_terminal_detached_started,
        "middle",
        "terminal",
        "detached",
        "started"
    );
    case!(
        middle_terminal_detached_terminal,
        "middle",
        "terminal",
        "detached",
        "terminal"
    );
    case!(
        middle_terminal_detached_unknown,
        "middle",
        "terminal",
        "detached",
        "unknown"
    );
    case!(
        middle_unknown_linked_none,
        "middle",
        "unknown",
        "linked",
        "none"
    );
    case!(
        middle_unknown_linked_queued,
        "middle",
        "unknown",
        "linked",
        "queued"
    );
    case!(
        middle_unknown_linked_started,
        "middle",
        "unknown",
        "linked",
        "started"
    );
    case!(
        middle_unknown_linked_terminal,
        "middle",
        "unknown",
        "linked",
        "terminal"
    );
    case!(
        middle_unknown_linked_unknown,
        "middle",
        "unknown",
        "linked",
        "unknown"
    );
    case!(
        middle_unknown_detached_none,
        "middle",
        "unknown",
        "detached",
        "none"
    );
    case!(
        middle_unknown_detached_queued,
        "middle",
        "unknown",
        "detached",
        "queued"
    );
    case!(
        middle_unknown_detached_started,
        "middle",
        "unknown",
        "detached",
        "started"
    );
    case!(
        middle_unknown_detached_terminal,
        "middle",
        "unknown",
        "detached",
        "terminal"
    );
    case!(
        middle_unknown_detached_unknown,
        "middle",
        "unknown",
        "detached",
        "unknown"
    );
    case!(
        tip_registered_linked_none,
        "tip",
        "registered",
        "linked",
        "none"
    );
    case!(
        tip_registered_linked_queued,
        "tip",
        "registered",
        "linked",
        "queued"
    );
    case!(
        tip_registered_linked_started,
        "tip",
        "registered",
        "linked",
        "started"
    );
    case!(
        tip_registered_linked_terminal,
        "tip",
        "registered",
        "linked",
        "terminal"
    );
    case!(
        tip_registered_linked_unknown,
        "tip",
        "registered",
        "linked",
        "unknown"
    );
    case!(
        tip_registered_detached_none,
        "tip",
        "registered",
        "detached",
        "none"
    );
    case!(
        tip_registered_detached_queued,
        "tip",
        "registered",
        "detached",
        "queued"
    );
    case!(
        tip_registered_detached_started,
        "tip",
        "registered",
        "detached",
        "started"
    );
    case!(
        tip_registered_detached_terminal,
        "tip",
        "registered",
        "detached",
        "terminal"
    );
    case!(
        tip_registered_detached_unknown,
        "tip",
        "registered",
        "detached",
        "unknown"
    );
    case!(tip_running_linked_none, "tip", "running", "linked", "none");
    case!(
        tip_running_linked_queued,
        "tip",
        "running",
        "linked",
        "queued"
    );
    case!(
        tip_running_linked_started,
        "tip",
        "running",
        "linked",
        "started"
    );
    case!(
        tip_running_linked_terminal,
        "tip",
        "running",
        "linked",
        "terminal"
    );
    case!(
        tip_running_linked_unknown,
        "tip",
        "running",
        "linked",
        "unknown"
    );
    case!(
        tip_running_detached_none,
        "tip",
        "running",
        "detached",
        "none"
    );
    case!(
        tip_running_detached_queued,
        "tip",
        "running",
        "detached",
        "queued"
    );
    case!(
        tip_running_detached_started,
        "tip",
        "running",
        "detached",
        "started"
    );
    case!(
        tip_running_detached_terminal,
        "tip",
        "running",
        "detached",
        "terminal"
    );
    case!(
        tip_running_detached_unknown,
        "tip",
        "running",
        "detached",
        "unknown"
    );
    case!(
        tip_terminal_linked_none,
        "tip",
        "terminal",
        "linked",
        "none"
    );
    case!(
        tip_terminal_linked_queued,
        "tip",
        "terminal",
        "linked",
        "queued"
    );
    case!(
        tip_terminal_linked_started,
        "tip",
        "terminal",
        "linked",
        "started"
    );
    case!(
        tip_terminal_linked_terminal,
        "tip",
        "terminal",
        "linked",
        "terminal"
    );
    case!(
        tip_terminal_linked_unknown,
        "tip",
        "terminal",
        "linked",
        "unknown"
    );
    case!(
        tip_terminal_detached_none,
        "tip",
        "terminal",
        "detached",
        "none"
    );
    case!(
        tip_terminal_detached_queued,
        "tip",
        "terminal",
        "detached",
        "queued"
    );
    case!(
        tip_terminal_detached_started,
        "tip",
        "terminal",
        "detached",
        "started"
    );
    case!(
        tip_terminal_detached_terminal,
        "tip",
        "terminal",
        "detached",
        "terminal"
    );
    case!(
        tip_terminal_detached_unknown,
        "tip",
        "terminal",
        "detached",
        "unknown"
    );
    case!(tip_unknown_linked_none, "tip", "unknown", "linked", "none");
    case!(
        tip_unknown_linked_queued,
        "tip",
        "unknown",
        "linked",
        "queued"
    );
    case!(
        tip_unknown_linked_started,
        "tip",
        "unknown",
        "linked",
        "started"
    );
    case!(
        tip_unknown_linked_terminal,
        "tip",
        "unknown",
        "linked",
        "terminal"
    );
    case!(
        tip_unknown_linked_unknown,
        "tip",
        "unknown",
        "linked",
        "unknown"
    );
    case!(
        tip_unknown_detached_none,
        "tip",
        "unknown",
        "detached",
        "none"
    );
    case!(
        tip_unknown_detached_queued,
        "tip",
        "unknown",
        "detached",
        "queued"
    );
    case!(
        tip_unknown_detached_started,
        "tip",
        "unknown",
        "detached",
        "started"
    );
    case!(
        tip_unknown_detached_terminal,
        "tip",
        "unknown",
        "detached",
        "terminal"
    );
    case!(
        tip_unknown_detached_unknown,
        "tip",
        "unknown",
        "detached",
        "unknown"
    );
}
mod independent {
    use super::*;
    fn check(kind: &str, status: &str, placement: &str) {
        let mut db = ready();
        compress(&db, "tip");
        let mut config = json!({});
        let source = if kind == "tool" { "tool" } else { "acp" };
        let created = if kind == "subagent" {
            "subagent"
        } else {
            "acp"
        };
        let key = match kind {
            "branch" => "_branched_from",
            "reset" => "_reset_from",
            "delegate" => "_delegate_from",
            _ => "_forked_from",
        };
        if !matches!(kind, "tool" | "subagent") {
            config[key] = json!(root())
        }
        db.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,created_source,parent_session_id,model_config) VALUES('sibling',0,'new',0,'{}',?,?,?,?)",params![source,created,root(),config.to_string()]).unwrap();
        if placement == "before" {
            worker(&db, "other", "sibling", status)
        }
        worker(&db, "orphan", "tip", "unknown");
        if placement == "after" {
            worker(&db, "other", "sibling", status)
        }
        issue(&mut db, 0).unwrap();
        inspect(&db, "other", status, false);
        inspect(&db, "orphan", "unknown", true);
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM sessions WHERE id='sibling' AND ended_at IS NULL"
            ),
            1
        );
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(fork_registered_before, "fork", "registered", "before");
    case!(fork_registered_after, "fork", "registered", "after");
    case!(fork_running_before, "fork", "running", "before");
    case!(fork_running_after, "fork", "running", "after");
    case!(fork_terminal_before, "fork", "terminal", "before");
    case!(fork_terminal_after, "fork", "terminal", "after");
    case!(fork_unknown_before, "fork", "unknown", "before");
    case!(fork_unknown_after, "fork", "unknown", "after");
    case!(branch_registered_before, "branch", "registered", "before");
    case!(branch_registered_after, "branch", "registered", "after");
    case!(branch_running_before, "branch", "running", "before");
    case!(branch_running_after, "branch", "running", "after");
    case!(branch_terminal_before, "branch", "terminal", "before");
    case!(branch_terminal_after, "branch", "terminal", "after");
    case!(branch_unknown_before, "branch", "unknown", "before");
    case!(branch_unknown_after, "branch", "unknown", "after");
    case!(reset_registered_before, "reset", "registered", "before");
    case!(reset_registered_after, "reset", "registered", "after");
    case!(reset_running_before, "reset", "running", "before");
    case!(reset_running_after, "reset", "running", "after");
    case!(reset_terminal_before, "reset", "terminal", "before");
    case!(reset_terminal_after, "reset", "terminal", "after");
    case!(reset_unknown_before, "reset", "unknown", "before");
    case!(reset_unknown_after, "reset", "unknown", "after");
    case!(
        delegate_registered_before,
        "delegate",
        "registered",
        "before"
    );
    case!(delegate_registered_after, "delegate", "registered", "after");
    case!(delegate_running_before, "delegate", "running", "before");
    case!(delegate_running_after, "delegate", "running", "after");
    case!(delegate_terminal_before, "delegate", "terminal", "before");
    case!(delegate_terminal_after, "delegate", "terminal", "after");
    case!(delegate_unknown_before, "delegate", "unknown", "before");
    case!(delegate_unknown_after, "delegate", "unknown", "after");
    case!(tool_registered_before, "tool", "registered", "before");
    case!(tool_registered_after, "tool", "registered", "after");
    case!(tool_running_before, "tool", "running", "before");
    case!(tool_running_after, "tool", "running", "after");
    case!(tool_terminal_before, "tool", "terminal", "before");
    case!(tool_terminal_after, "tool", "terminal", "after");
    case!(tool_unknown_before, "tool", "unknown", "before");
    case!(tool_unknown_after, "tool", "unknown", "after");
    case!(
        subagent_registered_before,
        "subagent",
        "registered",
        "before"
    );
    case!(subagent_registered_after, "subagent", "registered", "after");
    case!(subagent_running_before, "subagent", "running", "before");
    case!(subagent_running_after, "subagent", "running", "after");
    case!(subagent_terminal_before, "subagent", "terminal", "before");
    case!(subagent_terminal_after, "subagent", "terminal", "after");
    case!(subagent_unknown_before, "subagent", "unknown", "before");
    case!(subagent_unknown_after, "subagent", "unknown", "after");
}
mod leases {
    use super::*;
    fn check(kind: &str, expiry: &str, state: &str) {
        let mut db = ready();
        worker(&db, "orphan", &root(), state);
        let table = if kind == "compression" {
            "compression_locks"
        } else {
            "session_turn_leases"
        };
        db.execute(
            &format!("INSERT INTO {table} VALUES(?,'writer',0,?)"),
            params![root(), if expiry == "expired" { 1.0 } else { 9e12 }],
        )
        .unwrap();
        let result = issue(&mut db, 0);
        let allowed = expiry == "expired" && matches!(state, "terminal" | "unknown");
        assert_eq!(result.is_ok(), allowed, "{result:?}");
        inspect(&db, "orphan", state, allowed && state == "unknown");
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(
        compression_expired_registered,
        "compression",
        "expired",
        "registered"
    );
    case!(
        compression_expired_running,
        "compression",
        "expired",
        "running"
    );
    case!(
        compression_expired_terminal,
        "compression",
        "expired",
        "terminal"
    );
    case!(
        compression_expired_unknown,
        "compression",
        "expired",
        "unknown"
    );
    case!(
        compression_active_registered,
        "compression",
        "active",
        "registered"
    );
    case!(
        compression_active_running,
        "compression",
        "active",
        "running"
    );
    case!(
        compression_active_terminal,
        "compression",
        "active",
        "terminal"
    );
    case!(
        compression_active_unknown,
        "compression",
        "active",
        "unknown"
    );
    case!(turn_expired_registered, "turn", "expired", "registered");
    case!(turn_expired_running, "turn", "expired", "running");
    case!(turn_expired_terminal, "turn", "expired", "terminal");
    case!(turn_expired_unknown, "turn", "expired", "unknown");
    case!(turn_active_registered, "turn", "active", "registered");
    case!(turn_active_running, "turn", "active", "running");
    case!(turn_active_terminal, "turn", "active", "terminal");
    case!(turn_active_unknown, "turn", "active", "unknown");
}

#[test]
fn late_failure_restores_orphan_and_receipts() {
    let mut db = ready();
    worker(&db, "orphan", &root(), "unknown");
    db.execute_batch("CREATE TRIGGER late BEFORE UPDATE ON gateway_routing BEGIN SELECT RAISE(ABORT,'route'); END;").unwrap();
    assert!(issue(&mut db, 0).is_err());
    inspect(&db, "orphan", "unknown", false);
    db.execute_batch("DROP TRIGGER late").unwrap();
    issue(&mut db, 0).unwrap();
    inspect(&db, "orphan", "unknown", true)
}
#[test]
fn replay_does_not_discard_new_orphan() {
    let mut db = ready();
    let r = issue(&mut db, 0).unwrap();
    worker(
        &db,
        "new",
        r["result"]["target_session_id"].as_str().unwrap(),
        "unknown",
    );
    assert_eq!(issue(&mut db, 0).unwrap()["replayed"], true);
    inspect(&db, "new", "unknown", false)
}

mod target_scope {
    use super::*;
    use amateras_agent::persistence::sqlite::{
        conversation::_store::messages::latest_conversation_boundary,
        workers::_runtime_workers::runtime_lineage,
    };
    #[test]
    fn admission_only_schema() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,source TEXT,parent_session_id TEXT,model_config TEXT,end_reason TEXT);
 INSERT INTO sessions VALUES('owner','local',NULL,NULL,'compression'),('tip','acp','owner',NULL,NULL);").unwrap();
        assert_eq!(runtime_lineage(&db, "tip").unwrap(), ["owner", "tip"]);
    }
    #[test]
    fn boundary_is_scoped_by_both_keys() {
        let mut db = ready();
        assert_eq!(
            latest_conversation_boundary(&db, &route(), "local").unwrap(),
            None
        );
        issue(&mut db, 0).unwrap();
        for (key, source) in [
            (route(), "acp"),
            (route(), ""),
            ("".into(), "local"),
            ("other".into(), "local"),
        ] {
            assert_eq!(
                latest_conversation_boundary(&db, &key, source).unwrap(),
                None
            )
        }
        assert_eq!(
            latest_conversation_boundary(&db, &route(), "local").unwrap(),
            Some(1)
        );
    }
    #[test]
    fn reset_then_compress_uses_both_seeds() {
        for status in ["running", "unknown", "terminal"] {
            for position in ["owner", "parent", "tip"] {
                let mut db = ready();
                let first = issue(&mut db, 0).unwrap();
                let parent = first["result"]["target_session_id"].as_str().unwrap();
                compress(&db, "tip");
                let owner = root();
                let target = match position {
                    "owner" => &owner,
                    "parent" => parent,
                    _ => "tip",
                };
                worker(&db, "probe", target, status);
                let r = issue(&mut db, 1);
                assert_eq!(r.is_ok(), status != "running", "{r:?}");
                inspect(&db, "probe", status, status == "unknown");
                if let Ok(r) = r {
                    assert_eq!(r["result"]["previous_target_session_id"], "tip");
                    assert_eq!(r["result"]["execution_generation"], 2)
                }
            }
        }
    }
}
