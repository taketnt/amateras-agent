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

use client::*;
mod interleaving {
    use super::*;
    fn check(depth: usize, op: &str, race: &'static str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let original = stored(&db);
        let handle = db.clone();
        let physical = target.clone();
        let mut h = Owner {
            during: Some(Box::new(move || match race {
                "epoch" => {
                    handle
                        .execute("UPDATE runtime_epoch SET epoch=9", [])
                        .unwrap();
                }
                "generation" => {
                    handle
                        .execute(
                            "UPDATE sessions SET runtime_generation=1 WHERE id=?",
                            [root()],
                        )
                        .unwrap();
                }
                "revision" => {
                    handle
                        .execute(
                            "UPDATE sessions SET runtime_revision=1 WHERE id=?",
                            [root()],
                        )
                        .unwrap();
                }
                "active" => admit(&handle, &physical, "started", Some(1)),
                "unknown" => admit(&handle, &physical, "unknown", None),
                "policy" => {
                    let mut v = reset::saved(&handle);
                    v["policy"]["model"] = json!("other");
                    reset::save(&handle, &v);
                }
                "target" => {
                    handle
                        .execute(
                            "UPDATE sessions SET runtime_revision=4 WHERE id=?",
                            [&physical],
                        )
                        .unwrap();
                }
                _ => {
                    handle
                        .execute(
                            "INSERT INTO compression_locks VALUES(?,'other',0,9e12)",
                            [&physical],
                        )
                        .unwrap();
                }
            })),
            ..Default::default()
        };
        let reply = run(&repo, &mut h, &standard(op)).unwrap_err();
        let why = match race {
            "epoch" => "stale_epoch",
            "generation" => "stale_generation",
            "active" | "lock" => "session_busy",
            "unknown" => "unknown_execution",
            _ => "revision_conflict",
        };
        assert_eq!(reply.reason, why);
        assert_eq!(h.events, ["release"]);
        assert!(h.installed.is_none());
        if race == "policy" {
            assert_eq!(stored(&db)["model"], "other")
        } else {
            assert_eq!(stored(&db), original)
        }
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_epoch, 0, "model", "epoch");
    case!(root_model_generation, 0, "model", "generation");
    case!(root_model_revision, 0, "model", "revision");
    case!(root_model_active, 0, "model", "active");
    case!(root_model_unknown, 0, "model", "unknown");
    case!(root_model_policy, 0, "model", "policy");
    case!(root_model_target, 0, "model", "target");
    case!(root_model_lock, 0, "model", "lock");
    case!(root_reasoning_epoch, 0, "reasoning", "epoch");
    case!(root_reasoning_generation, 0, "reasoning", "generation");
    case!(root_reasoning_revision, 0, "reasoning", "revision");
    case!(root_reasoning_active, 0, "reasoning", "active");
    case!(root_reasoning_unknown, 0, "reasoning", "unknown");
    case!(root_reasoning_policy, 0, "reasoning", "policy");
    case!(root_reasoning_target, 0, "reasoning", "target");
    case!(root_reasoning_lock, 0, "reasoning", "lock");
    case!(root_workspace_epoch, 0, "workspace", "epoch");
    case!(root_workspace_generation, 0, "workspace", "generation");
    case!(root_workspace_revision, 0, "workspace", "revision");
    case!(root_workspace_active, 0, "workspace", "active");
    case!(root_workspace_unknown, 0, "workspace", "unknown");
    case!(root_workspace_policy, 0, "workspace", "policy");
    case!(root_workspace_target, 0, "workspace", "target");
    case!(root_workspace_lock, 0, "workspace", "lock");
    case!(root_edit_policy_epoch, 0, "edit_policy", "epoch");
    case!(root_edit_policy_generation, 0, "edit_policy", "generation");
    case!(root_edit_policy_revision, 0, "edit_policy", "revision");
    case!(root_edit_policy_active, 0, "edit_policy", "active");
    case!(root_edit_policy_unknown, 0, "edit_policy", "unknown");
    case!(root_edit_policy_policy, 0, "edit_policy", "policy");
    case!(root_edit_policy_target, 0, "edit_policy", "target");
    case!(root_edit_policy_lock, 0, "edit_policy", "lock");
    case!(root_editor_mcp_epoch, 0, "editor_mcp", "epoch");
    case!(root_editor_mcp_generation, 0, "editor_mcp", "generation");
    case!(root_editor_mcp_revision, 0, "editor_mcp", "revision");
    case!(root_editor_mcp_active, 0, "editor_mcp", "active");
    case!(root_editor_mcp_unknown, 0, "editor_mcp", "unknown");
    case!(root_editor_mcp_policy, 0, "editor_mcp", "policy");
    case!(root_editor_mcp_target, 0, "editor_mcp", "target");
    case!(root_editor_mcp_lock, 0, "editor_mcp", "lock");
    case!(child_model_epoch, 1, "model", "epoch");
    case!(child_model_generation, 1, "model", "generation");
    case!(child_model_revision, 1, "model", "revision");
    case!(child_model_active, 1, "model", "active");
    case!(child_model_unknown, 1, "model", "unknown");
    case!(child_model_policy, 1, "model", "policy");
    case!(child_model_target, 1, "model", "target");
    case!(child_model_lock, 1, "model", "lock");
    case!(child_reasoning_epoch, 1, "reasoning", "epoch");
    case!(child_reasoning_generation, 1, "reasoning", "generation");
    case!(child_reasoning_revision, 1, "reasoning", "revision");
    case!(child_reasoning_active, 1, "reasoning", "active");
    case!(child_reasoning_unknown, 1, "reasoning", "unknown");
    case!(child_reasoning_policy, 1, "reasoning", "policy");
    case!(child_reasoning_target, 1, "reasoning", "target");
    case!(child_reasoning_lock, 1, "reasoning", "lock");
    case!(child_workspace_epoch, 1, "workspace", "epoch");
    case!(child_workspace_generation, 1, "workspace", "generation");
    case!(child_workspace_revision, 1, "workspace", "revision");
    case!(child_workspace_active, 1, "workspace", "active");
    case!(child_workspace_unknown, 1, "workspace", "unknown");
    case!(child_workspace_policy, 1, "workspace", "policy");
    case!(child_workspace_target, 1, "workspace", "target");
    case!(child_workspace_lock, 1, "workspace", "lock");
    case!(child_edit_policy_epoch, 1, "edit_policy", "epoch");
    case!(child_edit_policy_generation, 1, "edit_policy", "generation");
    case!(child_edit_policy_revision, 1, "edit_policy", "revision");
    case!(child_edit_policy_active, 1, "edit_policy", "active");
    case!(child_edit_policy_unknown, 1, "edit_policy", "unknown");
    case!(child_edit_policy_policy, 1, "edit_policy", "policy");
    case!(child_edit_policy_target, 1, "edit_policy", "target");
    case!(child_edit_policy_lock, 1, "edit_policy", "lock");
    case!(child_editor_mcp_epoch, 1, "editor_mcp", "epoch");
    case!(child_editor_mcp_generation, 1, "editor_mcp", "generation");
    case!(child_editor_mcp_revision, 1, "editor_mcp", "revision");
    case!(child_editor_mcp_active, 1, "editor_mcp", "active");
    case!(child_editor_mcp_unknown, 1, "editor_mcp", "unknown");
    case!(child_editor_mcp_policy, 1, "editor_mcp", "policy");
    case!(child_editor_mcp_target, 1, "editor_mcp", "target");
    case!(child_editor_mcp_lock, 1, "editor_mcp", "lock");
    case!(grandchild_model_epoch, 2, "model", "epoch");
    case!(grandchild_model_generation, 2, "model", "generation");
    case!(grandchild_model_revision, 2, "model", "revision");
    case!(grandchild_model_active, 2, "model", "active");
    case!(grandchild_model_unknown, 2, "model", "unknown");
    case!(grandchild_model_policy, 2, "model", "policy");
    case!(grandchild_model_target, 2, "model", "target");
    case!(grandchild_model_lock, 2, "model", "lock");
    case!(grandchild_reasoning_epoch, 2, "reasoning", "epoch");
    case!(
        grandchild_reasoning_generation,
        2,
        "reasoning",
        "generation"
    );
    case!(grandchild_reasoning_revision, 2, "reasoning", "revision");
    case!(grandchild_reasoning_active, 2, "reasoning", "active");
    case!(grandchild_reasoning_unknown, 2, "reasoning", "unknown");
    case!(grandchild_reasoning_policy, 2, "reasoning", "policy");
    case!(grandchild_reasoning_target, 2, "reasoning", "target");
    case!(grandchild_reasoning_lock, 2, "reasoning", "lock");
    case!(grandchild_workspace_epoch, 2, "workspace", "epoch");
    case!(
        grandchild_workspace_generation,
        2,
        "workspace",
        "generation"
    );
    case!(grandchild_workspace_revision, 2, "workspace", "revision");
    case!(grandchild_workspace_active, 2, "workspace", "active");
    case!(grandchild_workspace_unknown, 2, "workspace", "unknown");
    case!(grandchild_workspace_policy, 2, "workspace", "policy");
    case!(grandchild_workspace_target, 2, "workspace", "target");
    case!(grandchild_workspace_lock, 2, "workspace", "lock");
    case!(grandchild_edit_policy_epoch, 2, "edit_policy", "epoch");
    case!(
        grandchild_edit_policy_generation,
        2,
        "edit_policy",
        "generation"
    );
    case!(
        grandchild_edit_policy_revision,
        2,
        "edit_policy",
        "revision"
    );
    case!(grandchild_edit_policy_active, 2, "edit_policy", "active");
    case!(grandchild_edit_policy_unknown, 2, "edit_policy", "unknown");
    case!(grandchild_edit_policy_policy, 2, "edit_policy", "policy");
    case!(grandchild_edit_policy_target, 2, "edit_policy", "target");
    case!(grandchild_edit_policy_lock, 2, "edit_policy", "lock");
    case!(grandchild_editor_mcp_epoch, 2, "editor_mcp", "epoch");
    case!(
        grandchild_editor_mcp_generation,
        2,
        "editor_mcp",
        "generation"
    );
    case!(grandchild_editor_mcp_revision, 2, "editor_mcp", "revision");
    case!(grandchild_editor_mcp_active, 2, "editor_mcp", "active");
    case!(grandchild_editor_mcp_unknown, 2, "editor_mcp", "unknown");
    case!(grandchild_editor_mcp_policy, 2, "editor_mcp", "policy");
    case!(grandchild_editor_mcp_target, 2, "editor_mcp", "target");
    case!(grandchild_editor_mcp_lock, 2, "editor_mcp", "lock");
}
mod rollback {
    use super::*;
    fn check(depth: usize, op: &str, point: &str, how: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let when = match point {
            "generation" => "UPDATE OF runtime_generation ON sessions",
            "revision" => "UPDATE OF runtime_revision ON sessions",
            "policy" => "UPDATE ON state_meta",
            _ => "INSERT ON state_meta",
        };
        let raise = if how == "ignore" {
            "IGNORE"
        } else {
            "ABORT,'interrupted'"
        };
        db.execute_batch(&format!(
            "CREATE TRIGGER cancel BEFORE {when} BEGIN SELECT RAISE({raise}); END;"
        ))
        .unwrap();
        let mut h = Owner::default();
        let before = reset::saved(&db);
        let p = standard(op);
        let state = compaction::counters(&db, &target);
        let source = compaction::counters(&db, &root());
        assert!(run(&repo, &mut h, &p).is_err());
        assert_eq!(state, compaction::counters(&db, &target));
        assert_eq!(source, compaction::counters(&db, &root()));
        assert_eq!(reset::saved(&db), before);
        assert_eq!(h.events, ["release"]);
        assert!(h.installed.is_none());
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
        db.execute_batch("DROP TRIGGER cancel").unwrap();
        let r = run(&repo, &mut h, &p).unwrap();
        assert_eq!(r["execution_generation"], 1);
        assert_eq!(r["revision"], 1);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(
        root_model_generation_abort,
        0,
        "model",
        "generation",
        "abort"
    );
    case!(
        root_model_generation_ignore,
        0,
        "model",
        "generation",
        "ignore"
    );
    case!(root_model_revision_abort, 0, "model", "revision", "abort");
    case!(root_model_revision_ignore, 0, "model", "revision", "ignore");
    case!(root_model_policy_abort, 0, "model", "policy", "abort");
    case!(root_model_policy_ignore, 0, "model", "policy", "ignore");
    case!(root_model_receipt_abort, 0, "model", "receipt", "abort");
    case!(root_model_receipt_ignore, 0, "model", "receipt", "ignore");
    case!(
        root_reasoning_generation_abort,
        0,
        "reasoning",
        "generation",
        "abort"
    );
    case!(
        root_reasoning_generation_ignore,
        0,
        "reasoning",
        "generation",
        "ignore"
    );
    case!(
        root_reasoning_revision_abort,
        0,
        "reasoning",
        "revision",
        "abort"
    );
    case!(
        root_reasoning_revision_ignore,
        0,
        "reasoning",
        "revision",
        "ignore"
    );
    case!(
        root_reasoning_policy_abort,
        0,
        "reasoning",
        "policy",
        "abort"
    );
    case!(
        root_reasoning_policy_ignore,
        0,
        "reasoning",
        "policy",
        "ignore"
    );
    case!(
        root_reasoning_receipt_abort,
        0,
        "reasoning",
        "receipt",
        "abort"
    );
    case!(
        root_reasoning_receipt_ignore,
        0,
        "reasoning",
        "receipt",
        "ignore"
    );
    case!(
        root_workspace_generation_abort,
        0,
        "workspace",
        "generation",
        "abort"
    );
    case!(
        root_workspace_generation_ignore,
        0,
        "workspace",
        "generation",
        "ignore"
    );
    case!(
        root_workspace_revision_abort,
        0,
        "workspace",
        "revision",
        "abort"
    );
    case!(
        root_workspace_revision_ignore,
        0,
        "workspace",
        "revision",
        "ignore"
    );
    case!(
        root_workspace_policy_abort,
        0,
        "workspace",
        "policy",
        "abort"
    );
    case!(
        root_workspace_policy_ignore,
        0,
        "workspace",
        "policy",
        "ignore"
    );
    case!(
        root_workspace_receipt_abort,
        0,
        "workspace",
        "receipt",
        "abort"
    );
    case!(
        root_workspace_receipt_ignore,
        0,
        "workspace",
        "receipt",
        "ignore"
    );
    case!(
        root_edit_policy_generation_abort,
        0,
        "edit_policy",
        "generation",
        "abort"
    );
    case!(
        root_edit_policy_generation_ignore,
        0,
        "edit_policy",
        "generation",
        "ignore"
    );
    case!(
        root_edit_policy_revision_abort,
        0,
        "edit_policy",
        "revision",
        "abort"
    );
    case!(
        root_edit_policy_revision_ignore,
        0,
        "edit_policy",
        "revision",
        "ignore"
    );
    case!(
        root_edit_policy_policy_abort,
        0,
        "edit_policy",
        "policy",
        "abort"
    );
    case!(
        root_edit_policy_policy_ignore,
        0,
        "edit_policy",
        "policy",
        "ignore"
    );
    case!(
        root_edit_policy_receipt_abort,
        0,
        "edit_policy",
        "receipt",
        "abort"
    );
    case!(
        root_edit_policy_receipt_ignore,
        0,
        "edit_policy",
        "receipt",
        "ignore"
    );
    case!(
        root_editor_mcp_generation_abort,
        0,
        "editor_mcp",
        "generation",
        "abort"
    );
    case!(
        root_editor_mcp_generation_ignore,
        0,
        "editor_mcp",
        "generation",
        "ignore"
    );
    case!(
        root_editor_mcp_revision_abort,
        0,
        "editor_mcp",
        "revision",
        "abort"
    );
    case!(
        root_editor_mcp_revision_ignore,
        0,
        "editor_mcp",
        "revision",
        "ignore"
    );
    case!(
        root_editor_mcp_policy_abort,
        0,
        "editor_mcp",
        "policy",
        "abort"
    );
    case!(
        root_editor_mcp_policy_ignore,
        0,
        "editor_mcp",
        "policy",
        "ignore"
    );
    case!(
        root_editor_mcp_receipt_abort,
        0,
        "editor_mcp",
        "receipt",
        "abort"
    );
    case!(
        root_editor_mcp_receipt_ignore,
        0,
        "editor_mcp",
        "receipt",
        "ignore"
    );
    case!(
        child_model_generation_abort,
        1,
        "model",
        "generation",
        "abort"
    );
    case!(
        child_model_generation_ignore,
        1,
        "model",
        "generation",
        "ignore"
    );
    case!(child_model_revision_abort, 1, "model", "revision", "abort");
    case!(
        child_model_revision_ignore,
        1,
        "model",
        "revision",
        "ignore"
    );
    case!(child_model_policy_abort, 1, "model", "policy", "abort");
    case!(child_model_policy_ignore, 1, "model", "policy", "ignore");
    case!(child_model_receipt_abort, 1, "model", "receipt", "abort");
    case!(child_model_receipt_ignore, 1, "model", "receipt", "ignore");
    case!(
        child_reasoning_generation_abort,
        1,
        "reasoning",
        "generation",
        "abort"
    );
    case!(
        child_reasoning_generation_ignore,
        1,
        "reasoning",
        "generation",
        "ignore"
    );
    case!(
        child_reasoning_revision_abort,
        1,
        "reasoning",
        "revision",
        "abort"
    );
    case!(
        child_reasoning_revision_ignore,
        1,
        "reasoning",
        "revision",
        "ignore"
    );
    case!(
        child_reasoning_policy_abort,
        1,
        "reasoning",
        "policy",
        "abort"
    );
    case!(
        child_reasoning_policy_ignore,
        1,
        "reasoning",
        "policy",
        "ignore"
    );
    case!(
        child_reasoning_receipt_abort,
        1,
        "reasoning",
        "receipt",
        "abort"
    );
    case!(
        child_reasoning_receipt_ignore,
        1,
        "reasoning",
        "receipt",
        "ignore"
    );
    case!(
        child_workspace_generation_abort,
        1,
        "workspace",
        "generation",
        "abort"
    );
    case!(
        child_workspace_generation_ignore,
        1,
        "workspace",
        "generation",
        "ignore"
    );
    case!(
        child_workspace_revision_abort,
        1,
        "workspace",
        "revision",
        "abort"
    );
    case!(
        child_workspace_revision_ignore,
        1,
        "workspace",
        "revision",
        "ignore"
    );
    case!(
        child_workspace_policy_abort,
        1,
        "workspace",
        "policy",
        "abort"
    );
    case!(
        child_workspace_policy_ignore,
        1,
        "workspace",
        "policy",
        "ignore"
    );
    case!(
        child_workspace_receipt_abort,
        1,
        "workspace",
        "receipt",
        "abort"
    );
    case!(
        child_workspace_receipt_ignore,
        1,
        "workspace",
        "receipt",
        "ignore"
    );
    case!(
        child_edit_policy_generation_abort,
        1,
        "edit_policy",
        "generation",
        "abort"
    );
    case!(
        child_edit_policy_generation_ignore,
        1,
        "edit_policy",
        "generation",
        "ignore"
    );
    case!(
        child_edit_policy_revision_abort,
        1,
        "edit_policy",
        "revision",
        "abort"
    );
    case!(
        child_edit_policy_revision_ignore,
        1,
        "edit_policy",
        "revision",
        "ignore"
    );
    case!(
        child_edit_policy_policy_abort,
        1,
        "edit_policy",
        "policy",
        "abort"
    );
    case!(
        child_edit_policy_policy_ignore,
        1,
        "edit_policy",
        "policy",
        "ignore"
    );
    case!(
        child_edit_policy_receipt_abort,
        1,
        "edit_policy",
        "receipt",
        "abort"
    );
    case!(
        child_edit_policy_receipt_ignore,
        1,
        "edit_policy",
        "receipt",
        "ignore"
    );
    case!(
        child_editor_mcp_generation_abort,
        1,
        "editor_mcp",
        "generation",
        "abort"
    );
    case!(
        child_editor_mcp_generation_ignore,
        1,
        "editor_mcp",
        "generation",
        "ignore"
    );
    case!(
        child_editor_mcp_revision_abort,
        1,
        "editor_mcp",
        "revision",
        "abort"
    );
    case!(
        child_editor_mcp_revision_ignore,
        1,
        "editor_mcp",
        "revision",
        "ignore"
    );
    case!(
        child_editor_mcp_policy_abort,
        1,
        "editor_mcp",
        "policy",
        "abort"
    );
    case!(
        child_editor_mcp_policy_ignore,
        1,
        "editor_mcp",
        "policy",
        "ignore"
    );
    case!(
        child_editor_mcp_receipt_abort,
        1,
        "editor_mcp",
        "receipt",
        "abort"
    );
    case!(
        child_editor_mcp_receipt_ignore,
        1,
        "editor_mcp",
        "receipt",
        "ignore"
    );
    case!(
        grandchild_model_generation_abort,
        2,
        "model",
        "generation",
        "abort"
    );
    case!(
        grandchild_model_generation_ignore,
        2,
        "model",
        "generation",
        "ignore"
    );
    case!(
        grandchild_model_revision_abort,
        2,
        "model",
        "revision",
        "abort"
    );
    case!(
        grandchild_model_revision_ignore,
        2,
        "model",
        "revision",
        "ignore"
    );
    case!(grandchild_model_policy_abort, 2, "model", "policy", "abort");
    case!(
        grandchild_model_policy_ignore,
        2,
        "model",
        "policy",
        "ignore"
    );
    case!(
        grandchild_model_receipt_abort,
        2,
        "model",
        "receipt",
        "abort"
    );
    case!(
        grandchild_model_receipt_ignore,
        2,
        "model",
        "receipt",
        "ignore"
    );
    case!(
        grandchild_reasoning_generation_abort,
        2,
        "reasoning",
        "generation",
        "abort"
    );
    case!(
        grandchild_reasoning_generation_ignore,
        2,
        "reasoning",
        "generation",
        "ignore"
    );
    case!(
        grandchild_reasoning_revision_abort,
        2,
        "reasoning",
        "revision",
        "abort"
    );
    case!(
        grandchild_reasoning_revision_ignore,
        2,
        "reasoning",
        "revision",
        "ignore"
    );
    case!(
        grandchild_reasoning_policy_abort,
        2,
        "reasoning",
        "policy",
        "abort"
    );
    case!(
        grandchild_reasoning_policy_ignore,
        2,
        "reasoning",
        "policy",
        "ignore"
    );
    case!(
        grandchild_reasoning_receipt_abort,
        2,
        "reasoning",
        "receipt",
        "abort"
    );
    case!(
        grandchild_reasoning_receipt_ignore,
        2,
        "reasoning",
        "receipt",
        "ignore"
    );
    case!(
        grandchild_workspace_generation_abort,
        2,
        "workspace",
        "generation",
        "abort"
    );
    case!(
        grandchild_workspace_generation_ignore,
        2,
        "workspace",
        "generation",
        "ignore"
    );
    case!(
        grandchild_workspace_revision_abort,
        2,
        "workspace",
        "revision",
        "abort"
    );
    case!(
        grandchild_workspace_revision_ignore,
        2,
        "workspace",
        "revision",
        "ignore"
    );
    case!(
        grandchild_workspace_policy_abort,
        2,
        "workspace",
        "policy",
        "abort"
    );
    case!(
        grandchild_workspace_policy_ignore,
        2,
        "workspace",
        "policy",
        "ignore"
    );
    case!(
        grandchild_workspace_receipt_abort,
        2,
        "workspace",
        "receipt",
        "abort"
    );
    case!(
        grandchild_workspace_receipt_ignore,
        2,
        "workspace",
        "receipt",
        "ignore"
    );
    case!(
        grandchild_edit_policy_generation_abort,
        2,
        "edit_policy",
        "generation",
        "abort"
    );
    case!(
        grandchild_edit_policy_generation_ignore,
        2,
        "edit_policy",
        "generation",
        "ignore"
    );
    case!(
        grandchild_edit_policy_revision_abort,
        2,
        "edit_policy",
        "revision",
        "abort"
    );
    case!(
        grandchild_edit_policy_revision_ignore,
        2,
        "edit_policy",
        "revision",
        "ignore"
    );
    case!(
        grandchild_edit_policy_policy_abort,
        2,
        "edit_policy",
        "policy",
        "abort"
    );
    case!(
        grandchild_edit_policy_policy_ignore,
        2,
        "edit_policy",
        "policy",
        "ignore"
    );
    case!(
        grandchild_edit_policy_receipt_abort,
        2,
        "edit_policy",
        "receipt",
        "abort"
    );
    case!(
        grandchild_edit_policy_receipt_ignore,
        2,
        "edit_policy",
        "receipt",
        "ignore"
    );
    case!(
        grandchild_editor_mcp_generation_abort,
        2,
        "editor_mcp",
        "generation",
        "abort"
    );
    case!(
        grandchild_editor_mcp_generation_ignore,
        2,
        "editor_mcp",
        "generation",
        "ignore"
    );
    case!(
        grandchild_editor_mcp_revision_abort,
        2,
        "editor_mcp",
        "revision",
        "abort"
    );
    case!(
        grandchild_editor_mcp_revision_ignore,
        2,
        "editor_mcp",
        "revision",
        "ignore"
    );
    case!(
        grandchild_editor_mcp_policy_abort,
        2,
        "editor_mcp",
        "policy",
        "abort"
    );
    case!(
        grandchild_editor_mcp_policy_ignore,
        2,
        "editor_mcp",
        "policy",
        "ignore"
    );
    case!(
        grandchild_editor_mcp_receipt_abort,
        2,
        "editor_mcp",
        "receipt",
        "abort"
    );
    case!(
        grandchild_editor_mcp_receipt_ignore,
        2,
        "editor_mcp",
        "receipt",
        "ignore"
    );
}
mod deferred {
    use super::*;
    fn check(depth: usize, op: &str, kind: &str) {
        let (db, repo, _) = ready(depth, "acp", false);
        let mut h = Owner::default();
        let mut pending = json!({"reasoning":"low"});
        let mut p = standard(op);
        if op == "reasoning" && kind == "preserve" {
            pending["application_id"] = json!("other");
            pending["payload"] = json!({"model":"pending","reasoning":"low"})
        }
        if op == "model" && kind == "remove" {
            p["payload"]["reasoning"] = json!("high")
        }
        stage(&db, pending.clone());
        let state = reset::saved(&db);
        let verb = if kind == "preserve" {
            "UPDATE"
        } else {
            "DELETE"
        };
        db.execute_batch(&format!("CREATE TRIGGER refuse BEFORE {verb} ON state_meta WHEN OLD.key LIKE '{DEFERRED_PICK_PREFIX}%' BEGIN SELECT RAISE(IGNORE);END;")).unwrap();
        assert_eq!(
            run(&repo, &mut h, &p).unwrap_err().reason,
            "revision_conflict"
        );
        assert_eq!(deferred(&db), pending);
        assert_eq!(state, reset::saved(&db));
        assert_eq!(h.events, ["release"]);
        assert_eq!(compaction::counters(&db, &root()).1, 0);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_preserve, 0, "model", "preserve");
    case!(root_model_remove, 0, "model", "remove");
    case!(root_reasoning_preserve, 0, "reasoning", "preserve");
    case!(root_reasoning_remove, 0, "reasoning", "remove");
    case!(child_model_preserve, 1, "model", "preserve");
    case!(child_model_remove, 1, "model", "remove");
    case!(child_reasoning_preserve, 1, "reasoning", "preserve");
    case!(child_reasoning_remove, 1, "reasoning", "remove");
    case!(grandchild_model_preserve, 2, "model", "preserve");
    case!(grandchild_model_remove, 2, "model", "remove");
    case!(grandchild_reasoning_preserve, 2, "reasoning", "preserve");
    case!(grandchild_reasoning_remove, 2, "reasoning", "remove");
}
mod recovery {
    use super::*;
    fn check(depth: usize, op: &str, fault: &str) {
        let (db, repo, _) = ready(depth, "acp", false);
        let mut h = Owner {
            fail: match fault {
                "publish" => "publish",
                "bind" => "bind",
                _ => "",
            },
            ..Default::default()
        };
        let mut p = standard(op);
        let first = run(&repo, &mut h, &p);
        if fault == "bind" {
            assert_eq!(first.unwrap_err().reason, "runtime_coordination_required");
            assert_eq!(h.events, ["release"]);
            assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
            return;
        }
        if fault == "publish" {
            assert_eq!(first.as_ref().unwrap_err().reason, "offline")
        } else {
            assert_eq!(first.as_ref().unwrap()["revision"], 1)
        }
        assert!(repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
        let old = stored(&db);
        if fault == "newer" {
            db.execute(
                "UPDATE sessions SET runtime_generation=2 WHERE id=?",
                [root()],
            )
            .unwrap();
        }
        if fault == "conflict" {
            p["expected_generation"] = json!(1)
        }
        h.fail = "bind";
        h.events.clear();
        h.installed = None;
        let reply = run(&repo, &mut h, &p);
        assert_eq!(h.times("bind"), 1);
        if fault == "conflict" {
            assert_eq!(reply.unwrap_err().reason, "admission_conflict");
            assert!(h.events.is_empty());
            return;
        }
        let result = reply.unwrap();
        assert_eq!(result["execution_generation"], 1);
        assert_eq!(stored(&db), old);
        if let Ok(original) = first {
            assert_eq!(original, result)
        }
        if fault == "newer" {
            assert!(h.events.is_empty() && h.installed.is_none());
            return;
        }
        assert!(h.events.contains(&"schedule"));
        assert!(!h.events.contains(&"commit") && !h.events.contains(&"update"));
        assert_eq!(h.installed.is_some(), op == "editor_mcp");
        assert_eq!(h.published, old);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_publish, 0, "model", "publish");
    case!(root_model_newer, 0, "model", "newer");
    case!(root_model_retry, 0, "model", "retry");
    case!(root_model_conflict, 0, "model", "conflict");
    case!(root_model_bind, 0, "model", "bind");
    case!(root_reasoning_publish, 0, "reasoning", "publish");
    case!(root_reasoning_newer, 0, "reasoning", "newer");
    case!(root_reasoning_retry, 0, "reasoning", "retry");
    case!(root_reasoning_conflict, 0, "reasoning", "conflict");
    case!(root_reasoning_bind, 0, "reasoning", "bind");
    case!(root_workspace_publish, 0, "workspace", "publish");
    case!(root_workspace_newer, 0, "workspace", "newer");
    case!(root_workspace_retry, 0, "workspace", "retry");
    case!(root_workspace_conflict, 0, "workspace", "conflict");
    case!(root_workspace_bind, 0, "workspace", "bind");
    case!(root_edit_policy_publish, 0, "edit_policy", "publish");
    case!(root_edit_policy_newer, 0, "edit_policy", "newer");
    case!(root_edit_policy_retry, 0, "edit_policy", "retry");
    case!(root_edit_policy_conflict, 0, "edit_policy", "conflict");
    case!(root_edit_policy_bind, 0, "edit_policy", "bind");
    case!(root_editor_mcp_publish, 0, "editor_mcp", "publish");
    case!(root_editor_mcp_newer, 0, "editor_mcp", "newer");
    case!(root_editor_mcp_retry, 0, "editor_mcp", "retry");
    case!(root_editor_mcp_conflict, 0, "editor_mcp", "conflict");
    case!(root_editor_mcp_bind, 0, "editor_mcp", "bind");
    case!(child_model_publish, 1, "model", "publish");
    case!(child_model_newer, 1, "model", "newer");
    case!(child_model_retry, 1, "model", "retry");
    case!(child_model_conflict, 1, "model", "conflict");
    case!(child_model_bind, 1, "model", "bind");
    case!(child_reasoning_publish, 1, "reasoning", "publish");
    case!(child_reasoning_newer, 1, "reasoning", "newer");
    case!(child_reasoning_retry, 1, "reasoning", "retry");
    case!(child_reasoning_conflict, 1, "reasoning", "conflict");
    case!(child_reasoning_bind, 1, "reasoning", "bind");
    case!(child_workspace_publish, 1, "workspace", "publish");
    case!(child_workspace_newer, 1, "workspace", "newer");
    case!(child_workspace_retry, 1, "workspace", "retry");
    case!(child_workspace_conflict, 1, "workspace", "conflict");
    case!(child_workspace_bind, 1, "workspace", "bind");
    case!(child_edit_policy_publish, 1, "edit_policy", "publish");
    case!(child_edit_policy_newer, 1, "edit_policy", "newer");
    case!(child_edit_policy_retry, 1, "edit_policy", "retry");
    case!(child_edit_policy_conflict, 1, "edit_policy", "conflict");
    case!(child_edit_policy_bind, 1, "edit_policy", "bind");
    case!(child_editor_mcp_publish, 1, "editor_mcp", "publish");
    case!(child_editor_mcp_newer, 1, "editor_mcp", "newer");
    case!(child_editor_mcp_retry, 1, "editor_mcp", "retry");
    case!(child_editor_mcp_conflict, 1, "editor_mcp", "conflict");
    case!(child_editor_mcp_bind, 1, "editor_mcp", "bind");
    case!(grandchild_model_publish, 2, "model", "publish");
    case!(grandchild_model_newer, 2, "model", "newer");
    case!(grandchild_model_retry, 2, "model", "retry");
    case!(grandchild_model_conflict, 2, "model", "conflict");
    case!(grandchild_model_bind, 2, "model", "bind");
    case!(grandchild_reasoning_publish, 2, "reasoning", "publish");
    case!(grandchild_reasoning_newer, 2, "reasoning", "newer");
    case!(grandchild_reasoning_retry, 2, "reasoning", "retry");
    case!(grandchild_reasoning_conflict, 2, "reasoning", "conflict");
    case!(grandchild_reasoning_bind, 2, "reasoning", "bind");
    case!(grandchild_workspace_publish, 2, "workspace", "publish");
    case!(grandchild_workspace_newer, 2, "workspace", "newer");
    case!(grandchild_workspace_retry, 2, "workspace", "retry");
    case!(grandchild_workspace_conflict, 2, "workspace", "conflict");
    case!(grandchild_workspace_bind, 2, "workspace", "bind");
    case!(grandchild_edit_policy_publish, 2, "edit_policy", "publish");
    case!(grandchild_edit_policy_newer, 2, "edit_policy", "newer");
    case!(grandchild_edit_policy_retry, 2, "edit_policy", "retry");
    case!(
        grandchild_edit_policy_conflict,
        2,
        "edit_policy",
        "conflict"
    );
    case!(grandchild_edit_policy_bind, 2, "edit_policy", "bind");
    case!(grandchild_editor_mcp_publish, 2, "editor_mcp", "publish");
    case!(grandchild_editor_mcp_newer, 2, "editor_mcp", "newer");
    case!(grandchild_editor_mcp_retry, 2, "editor_mcp", "retry");
    case!(grandchild_editor_mcp_conflict, 2, "editor_mcp", "conflict");
    case!(grandchild_editor_mcp_bind, 2, "editor_mcp", "bind");
}
