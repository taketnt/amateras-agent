#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;

#[path = "transfer/compaction.rs"]
pub mod compaction;
#[path = "transfer/reset.rs"]
pub mod reset;
use client::SessionRuntimeRepository;
use compaction::*;
mod interleaving {
    use super::*;
    fn check(depth: usize, kind: &'static str, shape: &str) {
        let (db, repo, target) = setup(depth, false, 4);
        let original = rows(&db, &target);
        let conn = db.clone();
        let id = target.clone();
        let mut h = Engine {
            denied: (kind == "revoke").then_some(2),
            during: Some(Box::new(move || {
                let stmt=match kind{
 "append"=>{append(&conn,&id,json!({"role":"user","content":"new"}));return},
 "rewrite"=>"UPDATE messages SET body=json_set(body,'$.content','other') WHERE session_id=? AND seq=0",
 "hide"=>"UPDATE messages SET body=json_set(body,'$.active',0) WHERE session_id=? AND seq=0",
 "swap"=>"UPDATE messages SET rowid=rowid+1000 WHERE session_id=? AND seq=0",
 "physical"=>"UPDATE sessions SET revision=revision+1 WHERE id=?",
 "runtime"=>"UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id=?",
 "generation"=>{conn.execute("UPDATE sessions SET runtime_generation=runtime_generation+1 WHERE id=?",[root()]).unwrap();return},
 "policy"=>{let mut v=reset::saved(&conn);v["policy"]["model"]=json!("new");reset::save(&conn,&v);return},
 "epoch"=>{conn.execute("UPDATE runtime_epoch SET epoch=9",[]).unwrap();return},
 "lock"=>"INSERT INTO compression_locks VALUES(?,'busy',1,9e12)",
 "lease"=>"INSERT INTO session_turn_leases VALUES(?,'busy',1,9e12)",
 "started"|"unknown"=>{admit(&conn,&id,kind,None);return},
 "worker"=>"INSERT INTO worker_executions(execution_id,session_id,kind,owner_epoch,generation,status,adoption_digest) VALUES('x',?,'child',4,0,'running','hash')",
 "archived"=>"UPDATE sessions SET archived=1 WHERE id=?",_=>return
 };
                conn.execute(stmt, [&id]).unwrap();
            })),
            ..Default::default()
        };
        let p = request(if shape == "full" {
            json!({})
        } else {
            json!({"partial":true,"keep_last":1})
        });
        let reason = match kind {
            "epoch" => "stale_epoch",
            "generation" => "stale_generation",
            "unknown" => "unknown_execution",
            "worker" | "started" | "lock" | "lease" | "archived" => "session_busy",
            "revoke" => "permission_denied",
            _ => "revision_conflict",
        };
        assert_eq!(run(&repo, &mut h, &p).unwrap_err().reason, reason);
        assert_eq!(h.events, ["release"]);
        assert_eq!(h.checks.get(), 2);
        let now = rows(&db, &target);
        assert_eq!(now.len(), 8 + usize::from(kind == "append"));
        assert!(!now
            .iter()
            .any(|m| m["_compressed_summary"] == true || m["compacted"] == 1));
        if kind == "rewrite" {
            assert_eq!(now[0]["content"], "other")
        } else if kind == "append" {
            assert_eq!(now[8]["content"], "new")
        } else if kind != "hide" && kind != "swap" {
            assert_eq!(now, original)
        }
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_append_full, 0, "append", "full");
    case!(root_append_partial, 0, "append", "partial");
    case!(root_rewrite_full, 0, "rewrite", "full");
    case!(root_rewrite_partial, 0, "rewrite", "partial");
    case!(root_hide_full, 0, "hide", "full");
    case!(root_hide_partial, 0, "hide", "partial");
    case!(root_swap_full, 0, "swap", "full");
    case!(root_swap_partial, 0, "swap", "partial");
    case!(root_physical_full, 0, "physical", "full");
    case!(root_physical_partial, 0, "physical", "partial");
    case!(root_runtime_full, 0, "runtime", "full");
    case!(root_runtime_partial, 0, "runtime", "partial");
    case!(root_generation_full, 0, "generation", "full");
    case!(root_generation_partial, 0, "generation", "partial");
    case!(root_policy_full, 0, "policy", "full");
    case!(root_policy_partial, 0, "policy", "partial");
    case!(root_epoch_full, 0, "epoch", "full");
    case!(root_epoch_partial, 0, "epoch", "partial");
    case!(root_lock_full, 0, "lock", "full");
    case!(root_lock_partial, 0, "lock", "partial");
    case!(root_lease_full, 0, "lease", "full");
    case!(root_lease_partial, 0, "lease", "partial");
    case!(root_started_full, 0, "started", "full");
    case!(root_started_partial, 0, "started", "partial");
    case!(root_unknown_full, 0, "unknown", "full");
    case!(root_unknown_partial, 0, "unknown", "partial");
    case!(root_worker_full, 0, "worker", "full");
    case!(root_worker_partial, 0, "worker", "partial");
    case!(root_archived_full, 0, "archived", "full");
    case!(root_archived_partial, 0, "archived", "partial");
    case!(root_revoke_full, 0, "revoke", "full");
    case!(root_revoke_partial, 0, "revoke", "partial");
    case!(child_append_full, 1, "append", "full");
    case!(child_append_partial, 1, "append", "partial");
    case!(child_rewrite_full, 1, "rewrite", "full");
    case!(child_rewrite_partial, 1, "rewrite", "partial");
    case!(child_hide_full, 1, "hide", "full");
    case!(child_hide_partial, 1, "hide", "partial");
    case!(child_swap_full, 1, "swap", "full");
    case!(child_swap_partial, 1, "swap", "partial");
    case!(child_physical_full, 1, "physical", "full");
    case!(child_physical_partial, 1, "physical", "partial");
    case!(child_runtime_full, 1, "runtime", "full");
    case!(child_runtime_partial, 1, "runtime", "partial");
    case!(child_generation_full, 1, "generation", "full");
    case!(child_generation_partial, 1, "generation", "partial");
    case!(child_policy_full, 1, "policy", "full");
    case!(child_policy_partial, 1, "policy", "partial");
    case!(child_epoch_full, 1, "epoch", "full");
    case!(child_epoch_partial, 1, "epoch", "partial");
    case!(child_lock_full, 1, "lock", "full");
    case!(child_lock_partial, 1, "lock", "partial");
    case!(child_lease_full, 1, "lease", "full");
    case!(child_lease_partial, 1, "lease", "partial");
    case!(child_started_full, 1, "started", "full");
    case!(child_started_partial, 1, "started", "partial");
    case!(child_unknown_full, 1, "unknown", "full");
    case!(child_unknown_partial, 1, "unknown", "partial");
    case!(child_worker_full, 1, "worker", "full");
    case!(child_worker_partial, 1, "worker", "partial");
    case!(child_archived_full, 1, "archived", "full");
    case!(child_archived_partial, 1, "archived", "partial");
    case!(child_revoke_full, 1, "revoke", "full");
    case!(child_revoke_partial, 1, "revoke", "partial");
    case!(grandchild_append_full, 2, "append", "full");
    case!(grandchild_append_partial, 2, "append", "partial");
    case!(grandchild_rewrite_full, 2, "rewrite", "full");
    case!(grandchild_rewrite_partial, 2, "rewrite", "partial");
    case!(grandchild_hide_full, 2, "hide", "full");
    case!(grandchild_hide_partial, 2, "hide", "partial");
    case!(grandchild_swap_full, 2, "swap", "full");
    case!(grandchild_swap_partial, 2, "swap", "partial");
    case!(grandchild_physical_full, 2, "physical", "full");
    case!(grandchild_physical_partial, 2, "physical", "partial");
    case!(grandchild_runtime_full, 2, "runtime", "full");
    case!(grandchild_runtime_partial, 2, "runtime", "partial");
    case!(grandchild_generation_full, 2, "generation", "full");
    case!(grandchild_generation_partial, 2, "generation", "partial");
    case!(grandchild_policy_full, 2, "policy", "full");
    case!(grandchild_policy_partial, 2, "policy", "partial");
    case!(grandchild_epoch_full, 2, "epoch", "full");
    case!(grandchild_epoch_partial, 2, "epoch", "partial");
    case!(grandchild_lock_full, 2, "lock", "full");
    case!(grandchild_lock_partial, 2, "lock", "partial");
    case!(grandchild_lease_full, 2, "lease", "full");
    case!(grandchild_lease_partial, 2, "lease", "partial");
    case!(grandchild_started_full, 2, "started", "full");
    case!(grandchild_started_partial, 2, "started", "partial");
    case!(grandchild_unknown_full, 2, "unknown", "full");
    case!(grandchild_unknown_partial, 2, "unknown", "partial");
    case!(grandchild_worker_full, 2, "worker", "full");
    case!(grandchild_worker_partial, 2, "worker", "partial");
    case!(grandchild_archived_full, 2, "archived", "full");
    case!(grandchild_archived_partial, 2, "archived", "partial");
    case!(grandchild_revoke_full, 2, "revoke", "full");
    case!(grandchild_revoke_partial, 2, "revoke", "partial");
}
mod atomic {
    use super::*;
    fn check(depth: usize, stage: &str, how: &str) {
        let (db, repo, target) = setup(depth, false, 4);
        let mut h = Engine::default();
        let when = match stage {
            "archive" => "UPDATE OF body ON messages WHEN OLD.seq=2",
            "replacement" => "INSERT ON messages WHEN NEW.seq=9",
            "physical" => "UPDATE OF revision ON sessions",
            "generation" => "UPDATE OF runtime_generation ON sessions",
            "logical" => "UPDATE OF runtime_revision ON sessions",
            _ => "INSERT ON state_meta",
        };
        let raise = if how == "ignore" {
            "IGNORE".to_owned()
        } else {
            format!("{how},'fault'")
        };
        db.execute_batch(&format!(
            "CREATE TRIGGER fault BEFORE {when} BEGIN SELECT RAISE({raise});END;"
        ))
        .unwrap();
        let p = request(json!({"partial":true,"keep_last":1}));
        let before = rows(&db, &target);
        let logical = counters(&db, &root());
        let physical = counters(&db, &target);
        assert!(run(&repo, &mut h, &p).is_err());
        assert_eq!(h.events, ["release"]);
        assert_eq!(before, rows(&db, &target));
        assert_eq!(logical, counters(&db, &root()));
        assert_eq!(physical, counters(&db, &target));
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
        db.execute_batch("DROP TRIGGER fault").unwrap();
        let result = run(&repo, &mut h, &p).unwrap();
        assert_eq!(result["execution_generation"], 1);
        assert_eq!(result["revision"], 1);
        assert_eq!(result["message_count"], 2);
        assert_eq!(live(&db, &target).len(), 2);
        assert_eq!(counters(&db, &target).3, 10)
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_archive_abort, 0, "archive", "abort");
    case!(root_archive_fail, 0, "archive", "fail");
    case!(root_archive_ignore, 0, "archive", "ignore");
    case!(root_replacement_abort, 0, "replacement", "abort");
    case!(root_replacement_fail, 0, "replacement", "fail");
    case!(root_replacement_ignore, 0, "replacement", "ignore");
    case!(root_physical_abort, 0, "physical", "abort");
    case!(root_physical_fail, 0, "physical", "fail");
    case!(root_physical_ignore, 0, "physical", "ignore");
    case!(root_generation_abort, 0, "generation", "abort");
    case!(root_generation_fail, 0, "generation", "fail");
    case!(root_generation_ignore, 0, "generation", "ignore");
    case!(root_logical_abort, 0, "logical", "abort");
    case!(root_logical_fail, 0, "logical", "fail");
    case!(root_logical_ignore, 0, "logical", "ignore");
    case!(root_receipt_abort, 0, "receipt", "abort");
    case!(root_receipt_fail, 0, "receipt", "fail");
    case!(root_receipt_ignore, 0, "receipt", "ignore");
    case!(child_archive_abort, 1, "archive", "abort");
    case!(child_archive_fail, 1, "archive", "fail");
    case!(child_archive_ignore, 1, "archive", "ignore");
    case!(child_replacement_abort, 1, "replacement", "abort");
    case!(child_replacement_fail, 1, "replacement", "fail");
    case!(child_replacement_ignore, 1, "replacement", "ignore");
    case!(child_physical_abort, 1, "physical", "abort");
    case!(child_physical_fail, 1, "physical", "fail");
    case!(child_physical_ignore, 1, "physical", "ignore");
    case!(child_generation_abort, 1, "generation", "abort");
    case!(child_generation_fail, 1, "generation", "fail");
    case!(child_generation_ignore, 1, "generation", "ignore");
    case!(child_logical_abort, 1, "logical", "abort");
    case!(child_logical_fail, 1, "logical", "fail");
    case!(child_logical_ignore, 1, "logical", "ignore");
    case!(child_receipt_abort, 1, "receipt", "abort");
    case!(child_receipt_fail, 1, "receipt", "fail");
    case!(child_receipt_ignore, 1, "receipt", "ignore");
    case!(grandchild_archive_abort, 2, "archive", "abort");
    case!(grandchild_archive_fail, 2, "archive", "fail");
    case!(grandchild_archive_ignore, 2, "archive", "ignore");
    case!(grandchild_replacement_abort, 2, "replacement", "abort");
    case!(grandchild_replacement_fail, 2, "replacement", "fail");
    case!(grandchild_replacement_ignore, 2, "replacement", "ignore");
    case!(grandchild_physical_abort, 2, "physical", "abort");
    case!(grandchild_physical_fail, 2, "physical", "fail");
    case!(grandchild_physical_ignore, 2, "physical", "ignore");
    case!(grandchild_generation_abort, 2, "generation", "abort");
    case!(grandchild_generation_fail, 2, "generation", "fail");
    case!(grandchild_generation_ignore, 2, "generation", "ignore");
    case!(grandchild_logical_abort, 2, "logical", "abort");
    case!(grandchild_logical_fail, 2, "logical", "fail");
    case!(grandchild_logical_ignore, 2, "logical", "ignore");
    case!(grandchild_receipt_abort, 2, "receipt", "abort");
    case!(grandchild_receipt_fail, 2, "receipt", "fail");
    case!(grandchild_receipt_ignore, 2, "receipt", "ignore");
}
mod invalid_results {
    use super::*;
    fn check(depth: usize, action: &'static str, mode: &str) {
        let (db, repo, target) = setup(depth, false, 4);
        let mut h = Engine {
            action,
            ..Default::default()
        };
        let before = rows(&db, &target);
        let p = request(json!({"partial":mode=="partial"}));
        assert_eq!(run(&repo, &mut h, &p).unwrap_err().reason, "invalid_params");
        assert_eq!(before, rows(&db, &target));
        assert_eq!(h.events, ["release"]);
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_orphan_full, 0, "orphan", "full");
    case!(root_orphan_partial, 0, "orphan", "partial");
    case!(root_foreign_full, 0, "foreign", "full");
    case!(root_foreign_partial, 0, "foreign", "partial");
    case!(root_bad_full, 0, "bad", "full");
    case!(root_bad_partial, 0, "bad", "partial");
    case!(child_orphan_full, 1, "orphan", "full");
    case!(child_orphan_partial, 1, "orphan", "partial");
    case!(child_foreign_full, 1, "foreign", "full");
    case!(child_foreign_partial, 1, "foreign", "partial");
    case!(child_bad_full, 1, "bad", "full");
    case!(child_bad_partial, 1, "bad", "partial");
    case!(grandchild_orphan_full, 2, "orphan", "full");
    case!(grandchild_orphan_partial, 2, "orphan", "partial");
    case!(grandchild_foreign_full, 2, "foreign", "full");
    case!(grandchild_foreign_partial, 2, "foreign", "partial");
    case!(grandchild_bad_full, 2, "bad", "full");
    case!(grandchild_bad_partial, 2, "bad", "partial");
}
