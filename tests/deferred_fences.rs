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
mod boundary {
    use super::*;
    fn check(depth: usize, kind: &str, scenario: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner {
            persistent: scenario != "unsupported",
            ..Default::default()
        };
        let p = request(kind, "queue");
        admit(&db, &target, "started", Some(1));
        queue(&repo, &mut h, &p).unwrap();
        let before = stored(&db);
        let slot = deferred(&db);
        if scenario != "still_busy" {
            finish(&db);
        }
        let mut viewer = actor(&["read", "control"]);
        match scenario {
            "denied" => h.deny = Some(h.times("check") + 1),
            "revoked" => h.revoked = true,
            "read_only" => viewer = actor(&["read"]),
            "no_read" => viewer = actor(&["control"]),
            "unknown" => admit(&db, &target, "unknown", None),
            "fresh" => {
                db.execute(
                    "UPDATE sessions SET runtime_revision=7,runtime_generation=8 WHERE id=?",
                    [root()],
                )
                .unwrap();
            }
            "publish" => h.fail = "publish",
            _ => {}
        }
        let r = apply_pending(
            &repo,
            if scenario == "epoch" { 3 } else { 4 },
            if scenario == "profile" {
                "else"
            } else {
                "work"
            },
            &viewer,
            &root(),
            &mut h,
            false,
        );
        match scenario {
            "publish" => {
                assert_eq!(r.unwrap_err().reason, "offline");
                assert_eq!(count(&h, "commit"), 1);
                assert!(deferred(&db).is_null());
                assert_eq!(count(&h, "update"), 0);
                return;
            }
            "fresh" => {
                assert!(r.unwrap().is_empty());
                let counters = compaction::counters(&db, &root());
                assert_eq!((counters.0, counters.1), (8, 9));
                assert!(deferred(&db).is_null());
                return;
            }
            "unsupported" => {
                let notices = r.unwrap();
                if kind == "persistent" {
                    assert_eq!(notices[0]["status"], "refused");
                    assert_eq!(notices[0]["operation"], "reasoning");
                    assert_eq!(before, stored(&db));
                } else {
                    assert!(notices.is_empty());
                    assert_eq!(count(&h, "commit"), 1)
                }
                assert!(deferred(&db).is_null());
                return;
            }
            "still_busy" | "unknown" => assert!(r.unwrap().is_empty()),
            "epoch" => assert_eq!(r.unwrap_err().reason, "stale_epoch"),
            _ => assert_eq!(r.unwrap_err().reason, "permission_denied"),
        }
        assert_eq!(deferred(&db), slot);
        assert_eq!(before, stored(&db));
        assert_eq!(h.times("bind"), 0);
        assert!(h.events.is_empty());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_denied, 0, "model", "denied");
    case!(root_model_read_only, 0, "model", "read_only");
    case!(root_model_no_read, 0, "model", "no_read");
    case!(root_model_profile, 0, "model", "profile");
    case!(root_model_epoch, 0, "model", "epoch");
    case!(root_model_still_busy, 0, "model", "still_busy");
    case!(root_model_unknown, 0, "model", "unknown");
    case!(root_model_fresh, 0, "model", "fresh");
    case!(root_model_revoked, 0, "model", "revoked");
    case!(root_model_publish, 0, "model", "publish");
    case!(root_model_unsupported, 0, "model", "unsupported");
    case!(root_inline_denied, 0, "inline", "denied");
    case!(root_inline_read_only, 0, "inline", "read_only");
    case!(root_inline_no_read, 0, "inline", "no_read");
    case!(root_inline_profile, 0, "inline", "profile");
    case!(root_inline_epoch, 0, "inline", "epoch");
    case!(root_inline_still_busy, 0, "inline", "still_busy");
    case!(root_inline_unknown, 0, "inline", "unknown");
    case!(root_inline_fresh, 0, "inline", "fresh");
    case!(root_inline_revoked, 0, "inline", "revoked");
    case!(root_inline_publish, 0, "inline", "publish");
    case!(root_inline_unsupported, 0, "inline", "unsupported");
    case!(root_reset_denied, 0, "reset", "denied");
    case!(root_reset_read_only, 0, "reset", "read_only");
    case!(root_reset_no_read, 0, "reset", "no_read");
    case!(root_reset_profile, 0, "reset", "profile");
    case!(root_reset_epoch, 0, "reset", "epoch");
    case!(root_reset_still_busy, 0, "reset", "still_busy");
    case!(root_reset_unknown, 0, "reset", "unknown");
    case!(root_reset_fresh, 0, "reset", "fresh");
    case!(root_reset_revoked, 0, "reset", "revoked");
    case!(root_reset_publish, 0, "reset", "publish");
    case!(root_reset_unsupported, 0, "reset", "unsupported");
    case!(root_other_denied, 0, "other", "denied");
    case!(root_other_read_only, 0, "other", "read_only");
    case!(root_other_no_read, 0, "other", "no_read");
    case!(root_other_profile, 0, "other", "profile");
    case!(root_other_epoch, 0, "other", "epoch");
    case!(root_other_still_busy, 0, "other", "still_busy");
    case!(root_other_unknown, 0, "other", "unknown");
    case!(root_other_fresh, 0, "other", "fresh");
    case!(root_other_revoked, 0, "other", "revoked");
    case!(root_other_publish, 0, "other", "publish");
    case!(root_other_unsupported, 0, "other", "unsupported");
    case!(root_reasoning_denied, 0, "reasoning", "denied");
    case!(root_reasoning_read_only, 0, "reasoning", "read_only");
    case!(root_reasoning_no_read, 0, "reasoning", "no_read");
    case!(root_reasoning_profile, 0, "reasoning", "profile");
    case!(root_reasoning_epoch, 0, "reasoning", "epoch");
    case!(root_reasoning_still_busy, 0, "reasoning", "still_busy");
    case!(root_reasoning_unknown, 0, "reasoning", "unknown");
    case!(root_reasoning_fresh, 0, "reasoning", "fresh");
    case!(root_reasoning_revoked, 0, "reasoning", "revoked");
    case!(root_reasoning_publish, 0, "reasoning", "publish");
    case!(root_reasoning_unsupported, 0, "reasoning", "unsupported");
    case!(root_clear_denied, 0, "clear", "denied");
    case!(root_clear_read_only, 0, "clear", "read_only");
    case!(root_clear_no_read, 0, "clear", "no_read");
    case!(root_clear_profile, 0, "clear", "profile");
    case!(root_clear_epoch, 0, "clear", "epoch");
    case!(root_clear_still_busy, 0, "clear", "still_busy");
    case!(root_clear_unknown, 0, "clear", "unknown");
    case!(root_clear_fresh, 0, "clear", "fresh");
    case!(root_clear_revoked, 0, "clear", "revoked");
    case!(root_clear_publish, 0, "clear", "publish");
    case!(root_clear_unsupported, 0, "clear", "unsupported");
    case!(root_persistent_denied, 0, "persistent", "denied");
    case!(root_persistent_read_only, 0, "persistent", "read_only");
    case!(root_persistent_no_read, 0, "persistent", "no_read");
    case!(root_persistent_profile, 0, "persistent", "profile");
    case!(root_persistent_epoch, 0, "persistent", "epoch");
    case!(root_persistent_still_busy, 0, "persistent", "still_busy");
    case!(root_persistent_unknown, 0, "persistent", "unknown");
    case!(root_persistent_fresh, 0, "persistent", "fresh");
    case!(root_persistent_revoked, 0, "persistent", "revoked");
    case!(root_persistent_publish, 0, "persistent", "publish");
    case!(root_persistent_unsupported, 0, "persistent", "unsupported");
    case!(child_model_denied, 1, "model", "denied");
    case!(child_model_read_only, 1, "model", "read_only");
    case!(child_model_no_read, 1, "model", "no_read");
    case!(child_model_profile, 1, "model", "profile");
    case!(child_model_epoch, 1, "model", "epoch");
    case!(child_model_still_busy, 1, "model", "still_busy");
    case!(child_model_unknown, 1, "model", "unknown");
    case!(child_model_fresh, 1, "model", "fresh");
    case!(child_model_revoked, 1, "model", "revoked");
    case!(child_model_publish, 1, "model", "publish");
    case!(child_model_unsupported, 1, "model", "unsupported");
    case!(child_inline_denied, 1, "inline", "denied");
    case!(child_inline_read_only, 1, "inline", "read_only");
    case!(child_inline_no_read, 1, "inline", "no_read");
    case!(child_inline_profile, 1, "inline", "profile");
    case!(child_inline_epoch, 1, "inline", "epoch");
    case!(child_inline_still_busy, 1, "inline", "still_busy");
    case!(child_inline_unknown, 1, "inline", "unknown");
    case!(child_inline_fresh, 1, "inline", "fresh");
    case!(child_inline_revoked, 1, "inline", "revoked");
    case!(child_inline_publish, 1, "inline", "publish");
    case!(child_inline_unsupported, 1, "inline", "unsupported");
    case!(child_reset_denied, 1, "reset", "denied");
    case!(child_reset_read_only, 1, "reset", "read_only");
    case!(child_reset_no_read, 1, "reset", "no_read");
    case!(child_reset_profile, 1, "reset", "profile");
    case!(child_reset_epoch, 1, "reset", "epoch");
    case!(child_reset_still_busy, 1, "reset", "still_busy");
    case!(child_reset_unknown, 1, "reset", "unknown");
    case!(child_reset_fresh, 1, "reset", "fresh");
    case!(child_reset_revoked, 1, "reset", "revoked");
    case!(child_reset_publish, 1, "reset", "publish");
    case!(child_reset_unsupported, 1, "reset", "unsupported");
    case!(child_other_denied, 1, "other", "denied");
    case!(child_other_read_only, 1, "other", "read_only");
    case!(child_other_no_read, 1, "other", "no_read");
    case!(child_other_profile, 1, "other", "profile");
    case!(child_other_epoch, 1, "other", "epoch");
    case!(child_other_still_busy, 1, "other", "still_busy");
    case!(child_other_unknown, 1, "other", "unknown");
    case!(child_other_fresh, 1, "other", "fresh");
    case!(child_other_revoked, 1, "other", "revoked");
    case!(child_other_publish, 1, "other", "publish");
    case!(child_other_unsupported, 1, "other", "unsupported");
    case!(child_reasoning_denied, 1, "reasoning", "denied");
    case!(child_reasoning_read_only, 1, "reasoning", "read_only");
    case!(child_reasoning_no_read, 1, "reasoning", "no_read");
    case!(child_reasoning_profile, 1, "reasoning", "profile");
    case!(child_reasoning_epoch, 1, "reasoning", "epoch");
    case!(child_reasoning_still_busy, 1, "reasoning", "still_busy");
    case!(child_reasoning_unknown, 1, "reasoning", "unknown");
    case!(child_reasoning_fresh, 1, "reasoning", "fresh");
    case!(child_reasoning_revoked, 1, "reasoning", "revoked");
    case!(child_reasoning_publish, 1, "reasoning", "publish");
    case!(child_reasoning_unsupported, 1, "reasoning", "unsupported");
    case!(child_clear_denied, 1, "clear", "denied");
    case!(child_clear_read_only, 1, "clear", "read_only");
    case!(child_clear_no_read, 1, "clear", "no_read");
    case!(child_clear_profile, 1, "clear", "profile");
    case!(child_clear_epoch, 1, "clear", "epoch");
    case!(child_clear_still_busy, 1, "clear", "still_busy");
    case!(child_clear_unknown, 1, "clear", "unknown");
    case!(child_clear_fresh, 1, "clear", "fresh");
    case!(child_clear_revoked, 1, "clear", "revoked");
    case!(child_clear_publish, 1, "clear", "publish");
    case!(child_clear_unsupported, 1, "clear", "unsupported");
    case!(child_persistent_denied, 1, "persistent", "denied");
    case!(child_persistent_read_only, 1, "persistent", "read_only");
    case!(child_persistent_no_read, 1, "persistent", "no_read");
    case!(child_persistent_profile, 1, "persistent", "profile");
    case!(child_persistent_epoch, 1, "persistent", "epoch");
    case!(child_persistent_still_busy, 1, "persistent", "still_busy");
    case!(child_persistent_unknown, 1, "persistent", "unknown");
    case!(child_persistent_fresh, 1, "persistent", "fresh");
    case!(child_persistent_revoked, 1, "persistent", "revoked");
    case!(child_persistent_publish, 1, "persistent", "publish");
    case!(child_persistent_unsupported, 1, "persistent", "unsupported");
    case!(grandchild_model_denied, 2, "model", "denied");
    case!(grandchild_model_read_only, 2, "model", "read_only");
    case!(grandchild_model_no_read, 2, "model", "no_read");
    case!(grandchild_model_profile, 2, "model", "profile");
    case!(grandchild_model_epoch, 2, "model", "epoch");
    case!(grandchild_model_still_busy, 2, "model", "still_busy");
    case!(grandchild_model_unknown, 2, "model", "unknown");
    case!(grandchild_model_fresh, 2, "model", "fresh");
    case!(grandchild_model_revoked, 2, "model", "revoked");
    case!(grandchild_model_publish, 2, "model", "publish");
    case!(grandchild_model_unsupported, 2, "model", "unsupported");
    case!(grandchild_inline_denied, 2, "inline", "denied");
    case!(grandchild_inline_read_only, 2, "inline", "read_only");
    case!(grandchild_inline_no_read, 2, "inline", "no_read");
    case!(grandchild_inline_profile, 2, "inline", "profile");
    case!(grandchild_inline_epoch, 2, "inline", "epoch");
    case!(grandchild_inline_still_busy, 2, "inline", "still_busy");
    case!(grandchild_inline_unknown, 2, "inline", "unknown");
    case!(grandchild_inline_fresh, 2, "inline", "fresh");
    case!(grandchild_inline_revoked, 2, "inline", "revoked");
    case!(grandchild_inline_publish, 2, "inline", "publish");
    case!(grandchild_inline_unsupported, 2, "inline", "unsupported");
    case!(grandchild_reset_denied, 2, "reset", "denied");
    case!(grandchild_reset_read_only, 2, "reset", "read_only");
    case!(grandchild_reset_no_read, 2, "reset", "no_read");
    case!(grandchild_reset_profile, 2, "reset", "profile");
    case!(grandchild_reset_epoch, 2, "reset", "epoch");
    case!(grandchild_reset_still_busy, 2, "reset", "still_busy");
    case!(grandchild_reset_unknown, 2, "reset", "unknown");
    case!(grandchild_reset_fresh, 2, "reset", "fresh");
    case!(grandchild_reset_revoked, 2, "reset", "revoked");
    case!(grandchild_reset_publish, 2, "reset", "publish");
    case!(grandchild_reset_unsupported, 2, "reset", "unsupported");
    case!(grandchild_other_denied, 2, "other", "denied");
    case!(grandchild_other_read_only, 2, "other", "read_only");
    case!(grandchild_other_no_read, 2, "other", "no_read");
    case!(grandchild_other_profile, 2, "other", "profile");
    case!(grandchild_other_epoch, 2, "other", "epoch");
    case!(grandchild_other_still_busy, 2, "other", "still_busy");
    case!(grandchild_other_unknown, 2, "other", "unknown");
    case!(grandchild_other_fresh, 2, "other", "fresh");
    case!(grandchild_other_revoked, 2, "other", "revoked");
    case!(grandchild_other_publish, 2, "other", "publish");
    case!(grandchild_other_unsupported, 2, "other", "unsupported");
    case!(grandchild_reasoning_denied, 2, "reasoning", "denied");
    case!(grandchild_reasoning_read_only, 2, "reasoning", "read_only");
    case!(grandchild_reasoning_no_read, 2, "reasoning", "no_read");
    case!(grandchild_reasoning_profile, 2, "reasoning", "profile");
    case!(grandchild_reasoning_epoch, 2, "reasoning", "epoch");
    case!(
        grandchild_reasoning_still_busy,
        2,
        "reasoning",
        "still_busy"
    );
    case!(grandchild_reasoning_unknown, 2, "reasoning", "unknown");
    case!(grandchild_reasoning_fresh, 2, "reasoning", "fresh");
    case!(grandchild_reasoning_revoked, 2, "reasoning", "revoked");
    case!(grandchild_reasoning_publish, 2, "reasoning", "publish");
    case!(
        grandchild_reasoning_unsupported,
        2,
        "reasoning",
        "unsupported"
    );
    case!(grandchild_clear_denied, 2, "clear", "denied");
    case!(grandchild_clear_read_only, 2, "clear", "read_only");
    case!(grandchild_clear_no_read, 2, "clear", "no_read");
    case!(grandchild_clear_profile, 2, "clear", "profile");
    case!(grandchild_clear_epoch, 2, "clear", "epoch");
    case!(grandchild_clear_still_busy, 2, "clear", "still_busy");
    case!(grandchild_clear_unknown, 2, "clear", "unknown");
    case!(grandchild_clear_fresh, 2, "clear", "fresh");
    case!(grandchild_clear_revoked, 2, "clear", "revoked");
    case!(grandchild_clear_publish, 2, "clear", "publish");
    case!(grandchild_clear_unsupported, 2, "clear", "unsupported");
    case!(grandchild_persistent_denied, 2, "persistent", "denied");
    case!(
        grandchild_persistent_read_only,
        2,
        "persistent",
        "read_only"
    );
    case!(grandchild_persistent_no_read, 2, "persistent", "no_read");
    case!(grandchild_persistent_profile, 2, "persistent", "profile");
    case!(grandchild_persistent_epoch, 2, "persistent", "epoch");
    case!(
        grandchild_persistent_still_busy,
        2,
        "persistent",
        "still_busy"
    );
    case!(grandchild_persistent_unknown, 2, "persistent", "unknown");
    case!(grandchild_persistent_fresh, 2, "persistent", "fresh");
    case!(grandchild_persistent_revoked, 2, "persistent", "revoked");
    case!(grandchild_persistent_publish, 2, "persistent", "publish");
    case!(
        grandchild_persistent_unsupported,
        2,
        "persistent",
        "unsupported"
    );
}
mod interleave {
    use super::*;
    fn check(depth: usize, kind: &str, race: &'static str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner {
            persistent: true,
            ..Default::default()
        };
        admit(&db, &target, "started", Some(1));
        queue(&repo, &mut h, &request(kind, "first")).unwrap();
        finish(&db);
        let slot = deferred(&db);
        let before = stored(&db);
        let c = db.clone();
        h.during = Some(Box::new(move || {
            let key = format!("{DEFERRED_PICK_PREFIX}{}", root());
            match race{
 "slot"=>{c.execute("UPDATE state_meta SET value=json_set(value,'$.changed',1) WHERE key=?",[key]).unwrap();}
 "delete"=>{c.execute("DELETE FROM state_meta WHERE key=?",[key]).unwrap();}
 "generation"=>{c.execute("UPDATE sessions SET runtime_generation=3 WHERE id=?",[root()]).unwrap();}
 "revision"=>{c.execute("UPDATE sessions SET runtime_revision=3 WHERE id=?",[root()]).unwrap();}
 "epoch"=>{c.execute("UPDATE runtime_epoch SET epoch=7",[]).unwrap();}
 "busy"=>admit(&c,&target,"started",Some(1)),
 _=>c.execute_batch(&format!("CREATE TRIGGER ignored BEFORE DELETE ON state_meta WHEN OLD.key LIKE '{DEFERRED_PICK_PREFIX}%' BEGIN SELECT RAISE(IGNORE); END")).unwrap(),
 }
        }));
        let r = drain(&repo, &mut h, false);
        if race == "epoch" {
            assert_eq!(r.unwrap_err().reason, "stale_epoch")
        } else {
            assert!(r.unwrap().is_empty())
        }
        assert_eq!(h.events, ["release"]);
        assert_eq!(before, stored(&db));
        match race {
            "slot" => assert_eq!(deferred(&db)["changed"], 1),
            "delete" => assert!(deferred(&db).is_null()),
            _ => assert_eq!(slot, deferred(&db)),
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_slot, 0, "model", "slot");
    case!(root_model_delete, 0, "model", "delete");
    case!(root_model_generation, 0, "model", "generation");
    case!(root_model_revision, 0, "model", "revision");
    case!(root_model_epoch, 0, "model", "epoch");
    case!(root_model_busy, 0, "model", "busy");
    case!(root_model_ignore, 0, "model", "ignore");
    case!(root_inline_slot, 0, "inline", "slot");
    case!(root_inline_delete, 0, "inline", "delete");
    case!(root_inline_generation, 0, "inline", "generation");
    case!(root_inline_revision, 0, "inline", "revision");
    case!(root_inline_epoch, 0, "inline", "epoch");
    case!(root_inline_busy, 0, "inline", "busy");
    case!(root_inline_ignore, 0, "inline", "ignore");
    case!(root_reasoning_slot, 0, "reasoning", "slot");
    case!(root_reasoning_delete, 0, "reasoning", "delete");
    case!(root_reasoning_generation, 0, "reasoning", "generation");
    case!(root_reasoning_revision, 0, "reasoning", "revision");
    case!(root_reasoning_epoch, 0, "reasoning", "epoch");
    case!(root_reasoning_busy, 0, "reasoning", "busy");
    case!(root_reasoning_ignore, 0, "reasoning", "ignore");
    case!(root_persistent_slot, 0, "persistent", "slot");
    case!(root_persistent_delete, 0, "persistent", "delete");
    case!(root_persistent_generation, 0, "persistent", "generation");
    case!(root_persistent_revision, 0, "persistent", "revision");
    case!(root_persistent_epoch, 0, "persistent", "epoch");
    case!(root_persistent_busy, 0, "persistent", "busy");
    case!(root_persistent_ignore, 0, "persistent", "ignore");
    case!(root_clear_slot, 0, "clear", "slot");
    case!(root_clear_delete, 0, "clear", "delete");
    case!(root_clear_generation, 0, "clear", "generation");
    case!(root_clear_revision, 0, "clear", "revision");
    case!(root_clear_epoch, 0, "clear", "epoch");
    case!(root_clear_busy, 0, "clear", "busy");
    case!(root_clear_ignore, 0, "clear", "ignore");
    case!(root_reset_slot, 0, "reset", "slot");
    case!(root_reset_delete, 0, "reset", "delete");
    case!(root_reset_generation, 0, "reset", "generation");
    case!(root_reset_revision, 0, "reset", "revision");
    case!(root_reset_epoch, 0, "reset", "epoch");
    case!(root_reset_busy, 0, "reset", "busy");
    case!(root_reset_ignore, 0, "reset", "ignore");
    case!(child_model_slot, 1, "model", "slot");
    case!(child_model_delete, 1, "model", "delete");
    case!(child_model_generation, 1, "model", "generation");
    case!(child_model_revision, 1, "model", "revision");
    case!(child_model_epoch, 1, "model", "epoch");
    case!(child_model_busy, 1, "model", "busy");
    case!(child_model_ignore, 1, "model", "ignore");
    case!(child_inline_slot, 1, "inline", "slot");
    case!(child_inline_delete, 1, "inline", "delete");
    case!(child_inline_generation, 1, "inline", "generation");
    case!(child_inline_revision, 1, "inline", "revision");
    case!(child_inline_epoch, 1, "inline", "epoch");
    case!(child_inline_busy, 1, "inline", "busy");
    case!(child_inline_ignore, 1, "inline", "ignore");
    case!(child_reasoning_slot, 1, "reasoning", "slot");
    case!(child_reasoning_delete, 1, "reasoning", "delete");
    case!(child_reasoning_generation, 1, "reasoning", "generation");
    case!(child_reasoning_revision, 1, "reasoning", "revision");
    case!(child_reasoning_epoch, 1, "reasoning", "epoch");
    case!(child_reasoning_busy, 1, "reasoning", "busy");
    case!(child_reasoning_ignore, 1, "reasoning", "ignore");
    case!(child_persistent_slot, 1, "persistent", "slot");
    case!(child_persistent_delete, 1, "persistent", "delete");
    case!(child_persistent_generation, 1, "persistent", "generation");
    case!(child_persistent_revision, 1, "persistent", "revision");
    case!(child_persistent_epoch, 1, "persistent", "epoch");
    case!(child_persistent_busy, 1, "persistent", "busy");
    case!(child_persistent_ignore, 1, "persistent", "ignore");
    case!(child_clear_slot, 1, "clear", "slot");
    case!(child_clear_delete, 1, "clear", "delete");
    case!(child_clear_generation, 1, "clear", "generation");
    case!(child_clear_revision, 1, "clear", "revision");
    case!(child_clear_epoch, 1, "clear", "epoch");
    case!(child_clear_busy, 1, "clear", "busy");
    case!(child_clear_ignore, 1, "clear", "ignore");
    case!(child_reset_slot, 1, "reset", "slot");
    case!(child_reset_delete, 1, "reset", "delete");
    case!(child_reset_generation, 1, "reset", "generation");
    case!(child_reset_revision, 1, "reset", "revision");
    case!(child_reset_epoch, 1, "reset", "epoch");
    case!(child_reset_busy, 1, "reset", "busy");
    case!(child_reset_ignore, 1, "reset", "ignore");
    case!(grandchild_model_slot, 2, "model", "slot");
    case!(grandchild_model_delete, 2, "model", "delete");
    case!(grandchild_model_generation, 2, "model", "generation");
    case!(grandchild_model_revision, 2, "model", "revision");
    case!(grandchild_model_epoch, 2, "model", "epoch");
    case!(grandchild_model_busy, 2, "model", "busy");
    case!(grandchild_model_ignore, 2, "model", "ignore");
    case!(grandchild_inline_slot, 2, "inline", "slot");
    case!(grandchild_inline_delete, 2, "inline", "delete");
    case!(grandchild_inline_generation, 2, "inline", "generation");
    case!(grandchild_inline_revision, 2, "inline", "revision");
    case!(grandchild_inline_epoch, 2, "inline", "epoch");
    case!(grandchild_inline_busy, 2, "inline", "busy");
    case!(grandchild_inline_ignore, 2, "inline", "ignore");
    case!(grandchild_reasoning_slot, 2, "reasoning", "slot");
    case!(grandchild_reasoning_delete, 2, "reasoning", "delete");
    case!(
        grandchild_reasoning_generation,
        2,
        "reasoning",
        "generation"
    );
    case!(grandchild_reasoning_revision, 2, "reasoning", "revision");
    case!(grandchild_reasoning_epoch, 2, "reasoning", "epoch");
    case!(grandchild_reasoning_busy, 2, "reasoning", "busy");
    case!(grandchild_reasoning_ignore, 2, "reasoning", "ignore");
    case!(grandchild_persistent_slot, 2, "persistent", "slot");
    case!(grandchild_persistent_delete, 2, "persistent", "delete");
    case!(
        grandchild_persistent_generation,
        2,
        "persistent",
        "generation"
    );
    case!(grandchild_persistent_revision, 2, "persistent", "revision");
    case!(grandchild_persistent_epoch, 2, "persistent", "epoch");
    case!(grandchild_persistent_busy, 2, "persistent", "busy");
    case!(grandchild_persistent_ignore, 2, "persistent", "ignore");
    case!(grandchild_clear_slot, 2, "clear", "slot");
    case!(grandchild_clear_delete, 2, "clear", "delete");
    case!(grandchild_clear_generation, 2, "clear", "generation");
    case!(grandchild_clear_revision, 2, "clear", "revision");
    case!(grandchild_clear_epoch, 2, "clear", "epoch");
    case!(grandchild_clear_busy, 2, "clear", "busy");
    case!(grandchild_clear_ignore, 2, "clear", "ignore");
    case!(grandchild_reset_slot, 2, "reset", "slot");
    case!(grandchild_reset_delete, 2, "reset", "delete");
    case!(grandchild_reset_generation, 2, "reset", "generation");
    case!(grandchild_reset_revision, 2, "reset", "revision");
    case!(grandchild_reset_epoch, 2, "reset", "epoch");
    case!(grandchild_reset_busy, 2, "reset", "busy");
    case!(grandchild_reset_ignore, 2, "reset", "ignore");
}
mod atomic {
    use super::*;
    fn check(depth: usize, kind: &str, scenario: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner::default();
        admit(&db, &target, "started", Some(1));
        let p = request(kind, "copy");
        let key = if scenario == "receipt" {
            "gateway.mutation.v1."
        } else {
            DEFERRED_PICK_PREFIX
        };
        let action = if scenario == "abort" {
            "ABORT,'fail'"
        } else {
            "IGNORE"
        };
        db.execute_batch(&format!("CREATE TRIGGER ignored BEFORE INSERT ON state_meta WHEN NEW.key LIKE '{key}%' BEGIN SELECT RAISE({action}); END")).unwrap();
        assert!(queue(&repo, &mut h, &p).is_err());
        assert!(deferred(&db).is_null());
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
        db.execute_batch("DROP TRIGGER ignored").unwrap();
        assert_eq!(queue(&repo, &mut h, &p).unwrap()["status"], "deferred");
        assert!(deferred(&db).is_object());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_receipt, 0, "model", "receipt");
    case!(root_model_slot, 0, "model", "slot");
    case!(root_model_abort, 0, "model", "abort");
    case!(root_reset_receipt, 0, "reset", "receipt");
    case!(root_reset_slot, 0, "reset", "slot");
    case!(root_reset_abort, 0, "reset", "abort");
    case!(root_reasoning_receipt, 0, "reasoning", "receipt");
    case!(root_reasoning_slot, 0, "reasoning", "slot");
    case!(root_reasoning_abort, 0, "reasoning", "abort");
    case!(root_clear_receipt, 0, "clear", "receipt");
    case!(root_clear_slot, 0, "clear", "slot");
    case!(root_clear_abort, 0, "clear", "abort");
    case!(child_model_receipt, 1, "model", "receipt");
    case!(child_model_slot, 1, "model", "slot");
    case!(child_model_abort, 1, "model", "abort");
    case!(child_reset_receipt, 1, "reset", "receipt");
    case!(child_reset_slot, 1, "reset", "slot");
    case!(child_reset_abort, 1, "reset", "abort");
    case!(child_reasoning_receipt, 1, "reasoning", "receipt");
    case!(child_reasoning_slot, 1, "reasoning", "slot");
    case!(child_reasoning_abort, 1, "reasoning", "abort");
    case!(child_clear_receipt, 1, "clear", "receipt");
    case!(child_clear_slot, 1, "clear", "slot");
    case!(child_clear_abort, 1, "clear", "abort");
    case!(grandchild_model_receipt, 2, "model", "receipt");
    case!(grandchild_model_slot, 2, "model", "slot");
    case!(grandchild_model_abort, 2, "model", "abort");
    case!(grandchild_reset_receipt, 2, "reset", "receipt");
    case!(grandchild_reset_slot, 2, "reset", "slot");
    case!(grandchild_reset_abort, 2, "reset", "abort");
    case!(grandchild_reasoning_receipt, 2, "reasoning", "receipt");
    case!(grandchild_reasoning_slot, 2, "reasoning", "slot");
    case!(grandchild_reasoning_abort, 2, "reasoning", "abort");
    case!(grandchild_clear_receipt, 2, "clear", "receipt");
    case!(grandchild_clear_slot, 2, "clear", "slot");
    case!(grandchild_clear_abort, 2, "clear", "abort");
}
