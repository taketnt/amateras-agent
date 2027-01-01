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

#[path = "transfer/refresh.rs"]
pub mod refresh;
use refresh::*;
mod commit {
    use super::*;
    fn check(depth: usize, source: &str, operation: &str, case: &str) {
        let (db, repo, target) = ready(depth, source, case == "bypass");
        let mut h = driver();
        let mut owner = Refreshes::default();
        // The lineage fixture already has a durable reasoning pick. An idle
        // chat without that pick follows the profile instead.
        if case == "idle" && operation == "full" {
            let mut receipt = reset::saved(&db);
            receipt["picks"] = json!(["workspace"]);
            reset::save(&db, &receipt);
        }
        let old = stored(&db);
        let before = rows(&db, &target);
        let mcp = operation == "mcp";
        let mode = if mcp {
            RefreshMode::Mcp
        } else {
            RefreshMode::Resume
        };
        match case {
            "queued" => admit(&db, &target, "queued", None),
            "running" => admit(&db, &target, "started", Some(1)),
            "unknown" => admit(&db, &target, "unknown", None),
            "drop_failure" => h.fail = "drop",
            "publish_failure" => h.fail = "publish",
            "selection" => h.fail = "selection",
            _ => {}
        }
        let first = refresh_once(&repo, &mut h, &mut owner, mode);
        match case {
            "bypass" => {
                assert_eq!(first.unwrap(), None);
                assert_eq!(h.reads.get(), 0);
                assert!(h.events.is_empty());
                assert_eq!(stored(&db), old);
                return;
            }
            "queued" | "running" | "unknown" => {
                assert_eq!(
                    first.unwrap_err().reason,
                    if case == "unknown" {
                        "unknown_execution"
                    } else {
                        "session_busy"
                    }
                );
                assert_eq!(stored(&db), old);
                assert_eq!(h.events, ["bind", "release"]);
                return;
            }
            "selection" => {
                if mcp {
                    assert_eq!(first.unwrap(), None)
                } else {
                    assert_eq!(first.unwrap_err().reason, "invalid_params")
                }
                assert_eq!(stored(&db), old);
                return;
            }
            "publish_failure" => {
                assert_eq!(first.unwrap_err().reason, "failed");
                h.fail = "";
                assert_eq!(
                    refresh_once(&repo, &mut h, &mut owner, RefreshMode::Adopt).unwrap(),
                    None
                );
                assert_eq!(h.times("publish"), 2);
            }
            _ => assert_eq!(first.unwrap(), Some(1)),
        }
        assert_eq!(stored(&db), h.published);
        assert_eq!(h.generation, 1);
        assert_eq!(h.times("drop"), usize::from(!mcp));
        assert_eq!(
            h.times("warning-failed"),
            usize::from(case == "drop_failure" && !mcp)
        );
        assert_eq!(h.times("schedule"), 1);
        assert_eq!(h.times("info"), 1);
        assert_eq!(h.times("commit"), 1);
        assert_eq!(h.published["credential_ref"], "ref");
        assert_eq!(h.published["config_secret_ref"], "scoped");
        assert_eq!(h.published["model"], old["model"]);
        assert_eq!(h.published["request_json"], old["request_json"]);
        assert_eq!(h.published["terminal_json"] == old["terminal_json"], mcp);
        assert_eq!(config(&db)["model"]["provider"], "old");
        assert_eq!(
            config(&db)["agent"]["reasoning_effort"],
            if !mcp && case == "idle" {
                "high"
            } else {
                "low"
            }
        );
        assert_eq!(
            h.published["toolsets"],
            if mcp {
                json!(["alpha", "base"])
            } else {
                json!(["alpha", "file"])
            }
        );
        assert_eq!(rows(&db, &target), before);
        let counters = compaction::counters(&db, &root());
        assert_eq!((counters.0, counters.1), (0, 1));
        if matches!(case, "unchanged" | "rotated") {
            h.changed = case == "rotated";
            let r = refresh_once(&repo, &mut h, &mut owner, mode).unwrap();
            assert_eq!(r, h.changed.then_some(2));
            assert_eq!(h.times("commit"), 1 + usize::from(h.changed));
            assert_eq!(h.times("drop"), usize::from(!mcp));
        }
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn idle() {
                check($x0, $x1, $x2, "idle")
            }
            #[test]
            fn bypass() {
                check($x0, $x1, $x2, "bypass")
            }
            #[test]
            fn unchanged() {
                check($x0, $x1, $x2, "unchanged")
            }
            #[test]
            fn rotated() {
                check($x0, $x1, $x2, "rotated")
            }
            #[test]
            fn drop_failure() {
                check($x0, $x1, $x2, "drop_failure")
            }
            #[test]
            fn publish_failure() {
                check($x0, $x1, $x2, "publish_failure")
            }
            #[test]
            fn queued() {
                check($x0, $x1, $x2, "queued")
            }
            #[test]
            fn running() {
                check($x0, $x1, $x2, "running")
            }
            #[test]
            fn unknown() {
                check($x0, $x1, $x2, "unknown")
            }
            #[test]
            fn selection() {
                check($x0, $x1, $x2, "selection")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod full {
                use super::*;
                axis3!($x0, $x1, "full");
            }
            mod mcp {
                use super::*;
                axis3!($x0, $x1, "mcp");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod tui {
                use super::*;
                axis2!($x0, "tui");
            }
            mod gui {
                use super::*;
                axis2!($x0, "gui");
            }
            mod cli {
                use super::*;
                axis2!($x0, "cli");
            }
            mod acp {
                use super::*;
                axis2!($x0, "acp");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod root {
                use super::*;
                axis1!(0);
            }
            mod child {
                use super::*;
                axis1!(1);
            }
            mod grandchild {
                use super::*;
                axis1!(2);
            }
        };
    }
    axis0!();
}
mod races {
    use super::*;
    fn check(depth: usize, source: &str, operation: &str, case: &'static str) {
        let (db, repo, target) = ready(depth, source, false);
        let mut h = driver();
        let old = stored(&db);
        let mut owner = Refreshes::default();
        let conn = db.clone();
        h.during = Some(Box::new(move || {
            match case{
 "epoch"=>{conn.execute("UPDATE runtime_epoch SET epoch=6",[]).unwrap();}
 "revision"=>{conn.execute("UPDATE sessions SET runtime_revision=1 WHERE id=?",[root()]).unwrap();}
 "generation"=>{conn.execute("UPDATE sessions SET runtime_generation=1 WHERE id=?",[root()]).unwrap();}
 "replaced"=>{let mut saved=reset::saved(&conn);saved["policy"]["model"]=json!("newer");reset::save(&conn,&saved);}
 "rollback"=>conn.execute_batch("CREATE TRIGGER stop BEFORE UPDATE OF runtime_generation ON sessions BEGIN SELECT RAISE(IGNORE);END").unwrap(),
 "admission"=>admit(&conn,&target,"started",Some(1)),
 _=>{}
 }
        }));
        h.fail = match case {
            "revoked" => "second",
            "owner" | "read" | "bind" | "deny" => case,
            _ => "",
        };
        let r = refresh_once(
            &repo,
            &mut h,
            &mut owner,
            if operation == "full" {
                RefreshMode::Resume
            } else {
                RefreshMode::Mcp
            },
        )
        .unwrap_err();
        assert_eq!(
            r.reason,
            match case {
                "epoch" => "stale_epoch",
                "admission" => "session_busy",
                "owner" | "deny" | "revoked" => "permission_denied",
                "read" => "unreadable",
                "bind" => "failed",
                "rollback" => "stale_generation",
                _ => "revision_conflict",
            }
        );
        assert_eq!(h.times("commit"), 0);
        assert_eq!(h.times("publish"), 0);
        assert_eq!(
            h.times("release"),
            usize::from(!matches!(case, "owner" | "deny" | "read"))
        );
        if case == "replaced" {
            assert_eq!(stored(&db)["model"], "newer")
        } else {
            assert_eq!(stored(&db), old)
        }
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn epoch() {
                check($x0, $x1, $x2, "epoch")
            }
            #[test]
            fn revision() {
                check($x0, $x1, $x2, "revision")
            }
            #[test]
            fn generation() {
                check($x0, $x1, $x2, "generation")
            }
            #[test]
            fn replaced() {
                check($x0, $x1, $x2, "replaced")
            }
            #[test]
            fn revoked() {
                check($x0, $x1, $x2, "revoked")
            }
            #[test]
            fn rollback() {
                check($x0, $x1, $x2, "rollback")
            }
            #[test]
            fn admission() {
                check($x0, $x1, $x2, "admission")
            }
            #[test]
            fn owner() {
                check($x0, $x1, $x2, "owner")
            }
            #[test]
            fn read() {
                check($x0, $x1, $x2, "read")
            }
            #[test]
            fn bind() {
                check($x0, $x1, $x2, "bind")
            }
            #[test]
            fn deny() {
                check($x0, $x1, $x2, "deny")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod full {
                use super::*;
                axis3!($x0, $x1, "full");
            }
            mod mcp {
                use super::*;
                axis3!($x0, $x1, "mcp");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod gui {
                use super::*;
                axis2!($x0, "gui");
            }
            mod acp {
                use super::*;
                axis2!($x0, "acp");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod root {
                use super::*;
                axis1!(0);
            }
            mod child {
                use super::*;
                axis1!(1);
            }
            mod grandchild {
                use super::*;
                axis1!(2);
            }
        };
    }
    axis0!();
}
