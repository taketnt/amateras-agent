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
#[path = "transfer/refresh.rs"]
pub mod refresh;
use refresh::*;
mod reload {
    use super::*;
    fn check(depth: usize, call: &str, case: &str, servers: &str) {
        let (db, repo, target) = ready(depth, "tui", case == "bypass");
        let mut h = driver();
        let mut owner = Refreshes::default();
        if case == "frozen" {
            let mut saved = reset::saved(&db);
            saved["policy"]["editor_mcp_json"] = json!("{}");
            reset::save(&db, &saved);
        }
        if case == "same" {
            refresh_once(&repo, &mut h, &mut owner, RefreshMode::Mcp).unwrap();
            h.events.clear()
        }
        if matches!(case, "running" | "queued" | "unknown") {
            admit(
                &db,
                &target,
                if case == "running" { "started" } else { case },
                Some(1),
            );
        }
        let original = stored(&db);
        let prior = mcp_revision(&config(&db));
        let mut p = json!({"session_id":root(),"confirm":true});
        if call != "interactive" {
            p["rev"] = json!(if call == "current" { &prior } else { "other" })
        }
        h.outcome.ready = ["alpha".into(), "parked".into(), "unrelated".into()].into();
        if servers != "ready" {
            h.outcome.failed.insert("offline".into());
            h.outcome.added.insert("offline".into());
        }
        if servers == "partial" {
            h.outcome.added.insert("alpha".into());
        }
        if servers == "removed" {
            h.outcome.removed.insert("removed".into());
        }
        let mut t = link();
        rpc(
            &mut t,
            &mut Host::default(),
            "session.resume",
            json!({"session_id":root()}),
        );
        let r = rpc(
            &mut t,
            &mut WithRefresh {
                runtime: &repo,
                epoch: 4,
                profile: "work",
                refreshes: &mut owner,
                host: &mut h,
            },
            "reload.mcp",
            p,
        );
        assert_eq!(
            h.times(if call == "interactive" {
                "manual"
            } else {
                "watch"
            }),
            1,
            "{r}"
        );
        assert_eq!(h.times("cache"), 1);
        if case != "apply" {
            assert_eq!(stored(&db), original);
        }
        if servers == "failed" && case != "apply" && call != "current" {
            assert_eq!(r["error"]["message"], "mcp_servers_unavailable", "{r}");
            return;
        }
        let v = &r["result"];
        assert_eq!(v["status"], "reloaded", "{r}");
        assert_eq!(
            v["session"],
            match case {
                "apply" => "applied",
                "same" | "frozen" | "bypass" => "unchanged",
                _ => "busy",
            }
        );
        assert_eq!(
            v["session_servers"],
            if matches!(case, "apply" | "same") {
                json!(["alpha"])
            } else {
                json!([])
            }
        );
        assert_eq!(v.get("unavailable").is_some(), servers != "ready");
        assert_eq!(
            v["loaded_rev"],
            if call == "interactive" {
                Value::Null
            } else {
                json!(mcp_revision(&config(&db)))
            }
        );
        let msg = v["message"].as_str().unwrap();
        assert!(!msg.contains("added: offline"));
        assert_eq!(msg.contains("removed: removed"), servers == "removed");
        assert_eq!(msg.contains("added: alpha"), servers == "partial");
        assert_eq!(stored(&db)["terminal_json"], original["terminal_json"]);
        assert_eq!(h.times("drop"), 0);
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn ready() {
                check($x0, $x1, $x2, "ready")
            }
            #[test]
            fn failed() {
                check($x0, $x1, $x2, "failed")
            }
            #[test]
            fn partial() {
                check($x0, $x1, $x2, "partial")
            }
            #[test]
            fn removed() {
                check($x0, $x1, $x2, "removed")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod apply {
                use super::*;
                axis3!($x0, $x1, "apply");
            }
            mod same {
                use super::*;
                axis3!($x0, $x1, "same");
            }
            mod queued {
                use super::*;
                axis3!($x0, $x1, "queued");
            }
            mod running {
                use super::*;
                axis3!($x0, $x1, "running");
            }
            mod unknown {
                use super::*;
                axis3!($x0, $x1, "unknown");
            }
            mod bypass {
                use super::*;
                axis3!($x0, $x1, "bypass");
            }
            mod frozen {
                use super::*;
                axis3!($x0, $x1, "frozen");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod interactive {
                use super::*;
                axis2!($x0, "interactive");
            }
            mod watcher {
                use super::*;
                axis2!($x0, "watcher");
            }
            mod current {
                use super::*;
                axis2!($x0, "current");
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
mod consent {
    use super::*;
    fn check(depth: usize, scope: &str, kind: &str, mode: &str) {
        let (db, repo, _) = ready(depth, "gui", false);
        let mut h = driver();
        h.prompted = kind != "silent";
        let mut owner = Refreshes::default();
        let mut t = link();
        let mut p = json!({});
        if scope == "local" {
            rpc(
                &mut t,
                &mut Host::default(),
                "session.resume",
                json!({"session_id":root()}),
            );
            p["session_id"] = json!(root());
        }
        if mode == "watcher" {
            p["rev"] = json!("revision");
        }
        match kind {
            "confirm" => p["confirm"] = json!(true),
            "always" => {
                p["always"] = json!(true);
                p["answer"] = json!("cancel");
                h.fail = "save";
            }
            "saved" => p["answer"] = json!("常に承認"),
            "cancel" => p["answer"] = json!("キャンセル"),
            "now" => p["answer"] = json!(" NOW "),
            _ => {}
        }
        let v = rpc(
            &mut t,
            &mut WithRefresh {
                runtime: &repo,
                epoch: 4,
                profile: "work",
                refreshes: &mut owner,
                host: &mut h,
            },
            "reload.mcp",
            p,
        );
        let result = &v["result"];
        assert_eq!(
            result["status"],
            match kind {
                "cancel" => "cancelled",
                "refused" => "confirm_required",
                _ => "reloaded",
            },
            "{v}"
        );
        if matches!(kind, "cancel" | "refused") {
            assert!(h.events.is_empty());
            return;
        }
        assert_eq!(
            h.times("save"),
            usize::from(matches!(kind, "saved" | "always"))
        );
        assert_eq!(result["opted_out"] == true, kind == "saved");
        assert_eq!(h.times("cache"), 1);
        assert_eq!(
            compaction::counters(&db, &root()).1,
            i64::from(scope == "local")
        );
        assert_eq!(result.get("session").is_some(), scope == "local");
        assert_eq!(
            result.get("loaded_rev").is_some(),
            scope == "local" && mode == "watcher"
        );
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn manual() {
                check($x0, $x1, $x2, "manual")
            }
            #[test]
            fn watcher() {
                check($x0, $x1, $x2, "watcher")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod confirm {
                use super::*;
                axis3!($x0, $x1, "confirm");
            }
            mod always {
                use super::*;
                axis3!($x0, $x1, "always");
            }
            mod now {
                use super::*;
                axis3!($x0, $x1, "now");
            }
            mod cancel {
                use super::*;
                axis3!($x0, $x1, "cancel");
            }
            mod refused {
                use super::*;
                axis3!($x0, $x1, "refused");
            }
            mod saved {
                use super::*;
                axis3!($x0, $x1, "saved");
            }
            mod silent {
                use super::*;
                axis3!($x0, $x1, "silent");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod local {
                use super::*;
                axis2!($x0, "local");
            }
            mod profile {
                use super::*;
                axis2!($x0, "profile");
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
mod resume {
    use super::*;
    fn check(depth: usize, source: &str, kind: &str) {
        let (db, repo, target) = ready(depth, source, kind == "bypass");
        let mut h = driver();
        let mut owner = Refreshes::default();
        let mut t = link();
        if matches!(kind, "running" | "queued" | "adoption") {
            admit(
                &db,
                &target,
                if kind == "queued" {
                    "queued"
                } else {
                    "started"
                },
                Some(1),
            );
        }
        if kind == "adoption" {
            h.bot.follows = true;
        }
        h.fail = match kind {
            "read" => "read",
            "terminal" => "terminal",
            "publication" => "publish",
            _ => "",
        };
        let mut open = |host: &mut Driver| {
            rpc(
                &mut t,
                &mut WithRefresh {
                    runtime: &repo,
                    epoch: 4,
                    profile: "work",
                    refreshes: &mut owner,
                    host,
                },
                "session.resume",
                json!({"session_id":root()}),
            )
        };
        let first = open(&mut h);
        assert_eq!(first["result"]["session_id"], root(), "{first}");
        let committed = matches!(kind, "normal" | "publication");
        assert_eq!(h.times("commit"), usize::from(committed));
        db.execute("DELETE FROM session_admissions", []).unwrap();
        h.fail = "";
        h.live["max_turns"] = json!(99);
        let second = open(&mut h);
        assert_eq!(second["result"]["session_id"], root(), "{second}");
        let applied = committed || kind == "adoption";
        assert_eq!(h.times("commit"), usize::from(applied));
        assert_eq!(h.times("schedule"), usize::from(applied));
        assert_eq!(second["result"]["execution_generation"], i64::from(applied));
        assert_ne!(config(&db)["max_turns"], 99);
        assert_eq!(
            h.reads.get(),
            match kind {
                "bypass" => 0,
                "adoption" => 2,
                _ => 1,
            }
        );
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn normal() {
                check($x0, $x1, "normal")
            }
            #[test]
            fn read() {
                check($x0, $x1, "read")
            }
            #[test]
            fn terminal() {
                check($x0, $x1, "terminal")
            }
            #[test]
            fn running() {
                check($x0, $x1, "running")
            }
            #[test]
            fn queued() {
                check($x0, $x1, "queued")
            }
            #[test]
            fn bypass() {
                check($x0, $x1, "bypass")
            }
            #[test]
            fn adoption() {
                check($x0, $x1, "adoption")
            }
            #[test]
            fn publication() {
                check($x0, $x1, "publication")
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
