#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/reset.rs"]
pub mod reset;
use fixture::*;
use reset::*;
#[path = "transfer/retirement.rs"]
pub mod retirement;
use amateras_agent::persistence::sqlite::authority::_runtime_guards::{
    delete_footprint, delete_targets,
};
use retirement::*;
fn child(db: &Connection, id: &str, parent: &str, kind: &str, marker: Value) {
    db.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,parent_session_id,model_config,created_source) VALUES(?,0,'new',1,'{}',?,?,?,?)",params![id,kind,parent,marker.to_string(),kind]).unwrap();
    append(db, id, json!({"role":"user","content":id}));
}
fn family() -> Connection {
    let db = ready();
    compress(&db, "middle");
    compress(&db, "tip");
    child(
        &db,
        "delegate",
        "tip",
        "subagent",
        json!({"_delegate_from":"tip"}),
    );
    db.execute_batch("UPDATE sessions SET end_reason='compression',ended_at=1 WHERE id='delegate'")
        .unwrap();
    child(&db, "continuation", "delegate", "subagent", json!({}));
    child(
        &db,
        "nested",
        "continuation",
        "subagent",
        json!({"_delegate_from":"continuation"}),
    );
    child(&db, "branch", "tip", "acp", json!({"_branched_from":"tip"}));
    child(&db, "unmarked", "tip", "subagent", json!({}));
    child(
        &db,
        "moved",
        "else",
        "subagent",
        json!({"_delegate_from":"tip"}),
    );
    db
}
mod guards {
    use super::*;
    fn check(node: &str, case: &str, requested: &str) {
        let mut db = family();
        db.execute_batch("UPDATE sessions SET pinned=0").unwrap();
        let owner = root();
        let sid = if node == "root" { &owner } else { node };
        match case {
            "registered" | "running" | "unknown" | "terminal" => worker(&db, sid, case),
            "queued" | "started" => admit(&db, sid, case, None),
            "uncertain" => admit(&db, sid, "unknown", None),
            "pinned" => {
                db.execute("UPDATE sessions SET pinned=1 WHERE id=?", [sid])
                    .unwrap();
            }
            "compression" => {
                db.execute(
                    "INSERT INTO compression_locks VALUES(?,'writer',1,9e12)",
                    [sid],
                )
                .unwrap();
            }
            "turn" => {
                db.execute(
                    "INSERT INTO session_turn_leases VALUES(?,'writer',1,9e12)",
                    [sid],
                )
                .unwrap();
            }
            _ => {}
        }
        let request = if requested == "root" { &owner } else { "tip" };
        let result = remove(&mut db, request, true, true);
        let closed = matches!(node, "root" | "middle" | "delegate");
        let allowed = matches!(case, "terminal" | "free")
            || case == "compression" && closed
            || case == "turn" && node == "middle";
        if allowed {
            let reply = result.unwrap();
            let ids = reply["deleted_ids"].as_array().unwrap();
            assert_eq!(ids.len(), 7);
            assert_eq!(ids[0], request);
            assert!(retired_session(&db, sid).unwrap());
            assert_eq!(count(&db, "SELECT count(*) FROM sessions"), 2);
            assert_eq!(count(&db,"SELECT count(*) FROM sessions WHERE parent_session_id IS NULL AND runtime_revision=1"),2);
            assert_eq!(rows(&db, "branch").len(), 1);
            assert_eq!(rows(&db, "unmarked").len(), 1);
        } else {
            let err = result.unwrap_err();
            assert_eq!(
                err.refusal_reason(),
                Some(match case {
                    "pinned" => "session_pinned",
                    "unknown" | "uncertain" => "unknown_execution",
                    _ => "session_busy",
                })
            );
            assert_eq!(count(&db, "SELECT count(*) FROM sessions"), 9);
            assert_eq!(count(&db, "SELECT count(*) FROM gateway_routing"), 1);
            assert!(!retired_session(&db, request).unwrap())
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_registered_root, "root", "registered", "root");
    case!(root_registered_tip, "root", "registered", "tip");
    case!(root_running_root, "root", "running", "root");
    case!(root_running_tip, "root", "running", "tip");
    case!(root_unknown_root, "root", "unknown", "root");
    case!(root_unknown_tip, "root", "unknown", "tip");
    case!(root_terminal_root, "root", "terminal", "root");
    case!(root_terminal_tip, "root", "terminal", "tip");
    case!(root_queued_root, "root", "queued", "root");
    case!(root_queued_tip, "root", "queued", "tip");
    case!(root_started_root, "root", "started", "root");
    case!(root_started_tip, "root", "started", "tip");
    case!(root_uncertain_root, "root", "uncertain", "root");
    case!(root_uncertain_tip, "root", "uncertain", "tip");
    case!(root_pinned_root, "root", "pinned", "root");
    case!(root_pinned_tip, "root", "pinned", "tip");
    case!(root_compression_root, "root", "compression", "root");
    case!(root_compression_tip, "root", "compression", "tip");
    case!(root_turn_root, "root", "turn", "root");
    case!(root_turn_tip, "root", "turn", "tip");
    case!(root_free_root, "root", "free", "root");
    case!(root_free_tip, "root", "free", "tip");
    case!(middle_registered_root, "middle", "registered", "root");
    case!(middle_registered_tip, "middle", "registered", "tip");
    case!(middle_running_root, "middle", "running", "root");
    case!(middle_running_tip, "middle", "running", "tip");
    case!(middle_unknown_root, "middle", "unknown", "root");
    case!(middle_unknown_tip, "middle", "unknown", "tip");
    case!(middle_terminal_root, "middle", "terminal", "root");
    case!(middle_terminal_tip, "middle", "terminal", "tip");
    case!(middle_queued_root, "middle", "queued", "root");
    case!(middle_queued_tip, "middle", "queued", "tip");
    case!(middle_started_root, "middle", "started", "root");
    case!(middle_started_tip, "middle", "started", "tip");
    case!(middle_uncertain_root, "middle", "uncertain", "root");
    case!(middle_uncertain_tip, "middle", "uncertain", "tip");
    case!(middle_pinned_root, "middle", "pinned", "root");
    case!(middle_pinned_tip, "middle", "pinned", "tip");
    case!(middle_compression_root, "middle", "compression", "root");
    case!(middle_compression_tip, "middle", "compression", "tip");
    case!(middle_turn_root, "middle", "turn", "root");
    case!(middle_turn_tip, "middle", "turn", "tip");
    case!(middle_free_root, "middle", "free", "root");
    case!(middle_free_tip, "middle", "free", "tip");
    case!(tip_registered_root, "tip", "registered", "root");
    case!(tip_registered_tip, "tip", "registered", "tip");
    case!(tip_running_root, "tip", "running", "root");
    case!(tip_running_tip, "tip", "running", "tip");
    case!(tip_unknown_root, "tip", "unknown", "root");
    case!(tip_unknown_tip, "tip", "unknown", "tip");
    case!(tip_terminal_root, "tip", "terminal", "root");
    case!(tip_terminal_tip, "tip", "terminal", "tip");
    case!(tip_queued_root, "tip", "queued", "root");
    case!(tip_queued_tip, "tip", "queued", "tip");
    case!(tip_started_root, "tip", "started", "root");
    case!(tip_started_tip, "tip", "started", "tip");
    case!(tip_uncertain_root, "tip", "uncertain", "root");
    case!(tip_uncertain_tip, "tip", "uncertain", "tip");
    case!(tip_pinned_root, "tip", "pinned", "root");
    case!(tip_pinned_tip, "tip", "pinned", "tip");
    case!(tip_compression_root, "tip", "compression", "root");
    case!(tip_compression_tip, "tip", "compression", "tip");
    case!(tip_turn_root, "tip", "turn", "root");
    case!(tip_turn_tip, "tip", "turn", "tip");
    case!(tip_free_root, "tip", "free", "root");
    case!(tip_free_tip, "tip", "free", "tip");
    case!(delegate_registered_root, "delegate", "registered", "root");
    case!(delegate_registered_tip, "delegate", "registered", "tip");
    case!(delegate_running_root, "delegate", "running", "root");
    case!(delegate_running_tip, "delegate", "running", "tip");
    case!(delegate_unknown_root, "delegate", "unknown", "root");
    case!(delegate_unknown_tip, "delegate", "unknown", "tip");
    case!(delegate_terminal_root, "delegate", "terminal", "root");
    case!(delegate_terminal_tip, "delegate", "terminal", "tip");
    case!(delegate_queued_root, "delegate", "queued", "root");
    case!(delegate_queued_tip, "delegate", "queued", "tip");
    case!(delegate_started_root, "delegate", "started", "root");
    case!(delegate_started_tip, "delegate", "started", "tip");
    case!(delegate_uncertain_root, "delegate", "uncertain", "root");
    case!(delegate_uncertain_tip, "delegate", "uncertain", "tip");
    case!(delegate_pinned_root, "delegate", "pinned", "root");
    case!(delegate_pinned_tip, "delegate", "pinned", "tip");
    case!(delegate_compression_root, "delegate", "compression", "root");
    case!(delegate_compression_tip, "delegate", "compression", "tip");
    case!(delegate_turn_root, "delegate", "turn", "root");
    case!(delegate_turn_tip, "delegate", "turn", "tip");
    case!(delegate_free_root, "delegate", "free", "root");
    case!(delegate_free_tip, "delegate", "free", "tip");
    case!(
        continuation_registered_root,
        "continuation",
        "registered",
        "root"
    );
    case!(
        continuation_registered_tip,
        "continuation",
        "registered",
        "tip"
    );
    case!(continuation_running_root, "continuation", "running", "root");
    case!(continuation_running_tip, "continuation", "running", "tip");
    case!(continuation_unknown_root, "continuation", "unknown", "root");
    case!(continuation_unknown_tip, "continuation", "unknown", "tip");
    case!(
        continuation_terminal_root,
        "continuation",
        "terminal",
        "root"
    );
    case!(continuation_terminal_tip, "continuation", "terminal", "tip");
    case!(continuation_queued_root, "continuation", "queued", "root");
    case!(continuation_queued_tip, "continuation", "queued", "tip");
    case!(continuation_started_root, "continuation", "started", "root");
    case!(continuation_started_tip, "continuation", "started", "tip");
    case!(
        continuation_uncertain_root,
        "continuation",
        "uncertain",
        "root"
    );
    case!(
        continuation_uncertain_tip,
        "continuation",
        "uncertain",
        "tip"
    );
    case!(continuation_pinned_root, "continuation", "pinned", "root");
    case!(continuation_pinned_tip, "continuation", "pinned", "tip");
    case!(
        continuation_compression_root,
        "continuation",
        "compression",
        "root"
    );
    case!(
        continuation_compression_tip,
        "continuation",
        "compression",
        "tip"
    );
    case!(continuation_turn_root, "continuation", "turn", "root");
    case!(continuation_turn_tip, "continuation", "turn", "tip");
    case!(continuation_free_root, "continuation", "free", "root");
    case!(continuation_free_tip, "continuation", "free", "tip");
    case!(nested_registered_root, "nested", "registered", "root");
    case!(nested_registered_tip, "nested", "registered", "tip");
    case!(nested_running_root, "nested", "running", "root");
    case!(nested_running_tip, "nested", "running", "tip");
    case!(nested_unknown_root, "nested", "unknown", "root");
    case!(nested_unknown_tip, "nested", "unknown", "tip");
    case!(nested_terminal_root, "nested", "terminal", "root");
    case!(nested_terminal_tip, "nested", "terminal", "tip");
    case!(nested_queued_root, "nested", "queued", "root");
    case!(nested_queued_tip, "nested", "queued", "tip");
    case!(nested_started_root, "nested", "started", "root");
    case!(nested_started_tip, "nested", "started", "tip");
    case!(nested_uncertain_root, "nested", "uncertain", "root");
    case!(nested_uncertain_tip, "nested", "uncertain", "tip");
    case!(nested_pinned_root, "nested", "pinned", "root");
    case!(nested_pinned_tip, "nested", "pinned", "tip");
    case!(nested_compression_root, "nested", "compression", "root");
    case!(nested_compression_tip, "nested", "compression", "tip");
    case!(nested_turn_root, "nested", "turn", "root");
    case!(nested_turn_tip, "nested", "turn", "tip");
    case!(nested_free_root, "nested", "free", "root");
    case!(nested_free_tip, "nested", "free", "tip");
    case!(moved_registered_root, "moved", "registered", "root");
    case!(moved_registered_tip, "moved", "registered", "tip");
    case!(moved_running_root, "moved", "running", "root");
    case!(moved_running_tip, "moved", "running", "tip");
    case!(moved_unknown_root, "moved", "unknown", "root");
    case!(moved_unknown_tip, "moved", "unknown", "tip");
    case!(moved_terminal_root, "moved", "terminal", "root");
    case!(moved_terminal_tip, "moved", "terminal", "tip");
    case!(moved_queued_root, "moved", "queued", "root");
    case!(moved_queued_tip, "moved", "queued", "tip");
    case!(moved_started_root, "moved", "started", "root");
    case!(moved_started_tip, "moved", "started", "tip");
    case!(moved_uncertain_root, "moved", "uncertain", "root");
    case!(moved_uncertain_tip, "moved", "uncertain", "tip");
    case!(moved_pinned_root, "moved", "pinned", "root");
    case!(moved_pinned_tip, "moved", "pinned", "tip");
    case!(moved_compression_root, "moved", "compression", "root");
    case!(moved_compression_tip, "moved", "compression", "tip");
    case!(moved_turn_root, "moved", "turn", "root");
    case!(moved_turn_tip, "moved", "turn", "tip");
    case!(moved_free_root, "moved", "free", "root");
    case!(moved_free_tip, "moved", "free", "tip");
}
mod edges {
    use super::*;
    fn check(kind: &str, owner: &str, state: &str) {
        let mut db = ready();
        db.execute(
            "DELETE FROM state_meta WHERE key=?",
            [format!("{POLICY_PREFIX}{}", root())],
        )
        .unwrap();
        if state == "closed" {
            db.execute_batch("UPDATE sessions SET end_reason='compression'")
                .unwrap()
        }
        let cfg = match kind {
            "delegate" => json!({"_delegate_from":root()}),
            "branch" => json!({"_branched_from":root()}),
            "reset" => json!({"_reset_from":root()}),
            "fork" => json!({"_forked_from":root()}),
            _ => json!({}),
        };
        child(
            &db,
            "child",
            &root(),
            match kind {
                "subagent" | "tool" => kind,
                _ => "local",
            },
            cfg,
        );
        let shared = owner == "same";
        let expected = kind == "delegate"
            || state == "closed" && shared && matches!(kind, "unmarked" | "other");
        let footprint = delete_footprint(&db, &root(), &|_, _| shared).unwrap();
        assert_eq!(footprint.children.len(), 1);
        let result = remove(&mut db, &root(), false, shared).unwrap();
        assert_eq!(
            result["deleted_ids"].as_array().unwrap().len(),
            1 + usize::from(expected)
        );
        assert_eq!(retired_session(&db, "child").unwrap(), expected);
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM sessions WHERE parent_session_id IS NOT NULL"
            ),
            0
        )
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(delegate_same_closed, "delegate", "same", "closed");
    case!(delegate_same_open, "delegate", "same", "open");
    case!(delegate_foreign_closed, "delegate", "foreign", "closed");
    case!(delegate_foreign_open, "delegate", "foreign", "open");
    case!(unmarked_same_closed, "unmarked", "same", "closed");
    case!(unmarked_same_open, "unmarked", "same", "open");
    case!(unmarked_foreign_closed, "unmarked", "foreign", "closed");
    case!(unmarked_foreign_open, "unmarked", "foreign", "open");
    case!(branch_same_closed, "branch", "same", "closed");
    case!(branch_same_open, "branch", "same", "open");
    case!(branch_foreign_closed, "branch", "foreign", "closed");
    case!(branch_foreign_open, "branch", "foreign", "open");
    case!(reset_same_closed, "reset", "same", "closed");
    case!(reset_same_open, "reset", "same", "open");
    case!(reset_foreign_closed, "reset", "foreign", "closed");
    case!(reset_foreign_open, "reset", "foreign", "open");
    case!(fork_same_closed, "fork", "same", "closed");
    case!(fork_same_open, "fork", "same", "open");
    case!(fork_foreign_closed, "fork", "foreign", "closed");
    case!(fork_foreign_open, "fork", "foreign", "open");
    case!(tool_same_closed, "tool", "same", "closed");
    case!(tool_same_open, "tool", "same", "open");
    case!(tool_foreign_closed, "tool", "foreign", "closed");
    case!(tool_foreign_open, "tool", "foreign", "open");
    case!(subagent_same_closed, "subagent", "same", "closed");
    case!(subagent_same_open, "subagent", "same", "open");
    case!(subagent_foreign_closed, "subagent", "foreign", "closed");
    case!(subagent_foreign_open, "subagent", "foreign", "open");
    case!(other_same_closed, "other", "same", "closed");
    case!(other_same_open, "other", "same", "open");
    case!(other_foreign_closed, "other", "foreign", "closed");
    case!(other_foreign_open, "other", "foreign", "open");
}

#[test]
fn cycles_and_delegate_anchors() {
    let db = family();
    db.execute(
        "UPDATE sessions SET model_config=json_object('_delegate_from','nested') WHERE id=?",
        [root()],
    )
    .unwrap();
    let ids = delete_targets(&db, "tip", &|anchor, id| {
        anchor == "delegate" && id == "continuation"
    })
    .unwrap();
    assert_eq!(ids.len(), 7);
    assert_eq!(ids[0], "tip");
    assert!(ids.contains(&root()));
    let isolated = delete_targets(&db, "tip", &|_, _| false).unwrap();
    assert!(!isolated
        .iter()
        .any(|s| s == "continuation" || s == "nested"))
}
#[test]
fn pin_override_is_explicit() {
    let mut db = family();
    assert_eq!(
        remove(&mut db, "middle", true, true)
            .unwrap_err()
            .refusal_reason(),
        Some("session_pinned")
    );
    let result = remove(&mut db, "middle", false, true).unwrap();
    assert_eq!(result["deleted_ids"][0], "middle");
    assert_eq!(conversation_generation(&db, "local", &route()).unwrap(), 3)
}
#[test]
fn reset_and_compression_are_one_logical_delete() {
    let mut db = ready();
    compress(&db, "before");
    let first = issue(&mut db, 0).unwrap();
    compress(&db, "after");
    let r = remove(&mut db, "after", false, false).unwrap();
    let ids = r["deleted_ids"].as_array().unwrap();
    assert_eq!(ids.len(), 4);
    assert!(ids.contains(&first["result"]["target_session_id"]));
    assert_eq!(count(&db, "SELECT count(*) FROM sessions"), 0)
}
