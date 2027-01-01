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
mod guards {
    use super::*;
    fn check(depth: usize, scope: &str, case: &str, kind: &str) {
        let (db, repo, _) = ready(depth, "tui", false);
        let mut owner = Refreshes::default();
        let mut h = driver();
        let old = stored(&db);
        let mut viewer = if case == "readonly" {
            actor(&["read"])
        } else {
            actor(&["read", "control"])
        };
        let mut p = json!({"confirm":true});
        if scope == "session" {
            p["session_id"] = json!(root())
        }
        if case == "draining" {
            viewer.draining = true
        }
        if case == "mismatch" {
            p["profile"] = json!("another")
        }
        if case == "bad_params" {
            p["extra"] = json!("unknown")
        }
        if kind == "watch" {
            p["rev"] = json!("new")
        }
        if kind == "always" {
            p["always"] = json!(true)
        }
        let result = RefreshSession {
            store: &repo,
            epoch: if case == "stale" { 3 } else { 4 },
            profile: if case == "scope" { "other" } else { "work" },
            actor: &viewer,
            host: &mut h,
            refreshes: &mut owner,
        }
        .reload_mcp(&p);
        if case == "regular" {
            let v = result.unwrap();
            assert_eq!(v["status"], "reloaded");
            assert_eq!(h.times("save"), usize::from(kind == "always"));
            assert_eq!(h.times("cache"), 1);
            return;
        }
        assert_eq!(
            result.unwrap_err().reason,
            match case {
                "scope" | "readonly" => "permission_denied",
                "draining" => "runtime_draining",
                "mismatch" => "profile_mismatch",
                "bad_params" => "invalid_params",
                _ => "stale_epoch",
            }
        );
        assert!(h.events.is_empty());
        assert_eq!(h.reads.get(), 0);
        assert_eq!(stored(&db), old);
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn manual() {
                check($x0, $x1, $x2, "manual")
            }
            #[test]
            fn watch() {
                check($x0, $x1, $x2, "watch")
            }
            #[test]
            fn always() {
                check($x0, $x1, $x2, "always")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod scope {
                use super::*;
                axis3!($x0, $x1, "scope");
            }
            mod readonly {
                use super::*;
                axis3!($x0, $x1, "readonly");
            }
            mod draining {
                use super::*;
                axis3!($x0, $x1, "draining");
            }
            mod mismatch {
                use super::*;
                axis3!($x0, $x1, "mismatch");
            }
            mod bad_params {
                use super::*;
                axis3!($x0, $x1, "bad_params");
            }
            mod stale {
                use super::*;
                axis3!($x0, $x1, "stale");
            }
            mod regular {
                use super::*;
                axis3!($x0, $x1, "regular");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod session {
                use super::*;
                axis2!($x0, "session");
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
mod terminal_errors {
    use super::*;
    fn check(depth: usize, source: &str, case: &'static str) {
        let (db, repo, _) = ready(depth, source, false);
        let mut h = driver();
        let mut owner = Refreshes::default();
        h.fail = match case {
            "deny" | "second" => case,
            "failed" => "manual",
            "rejected" => "save",
            _ => "",
        };
        let viewer = if case == "detached" {
            actor(&["control"])
        } else {
            actor(&["read", "control"])
        };
        h.live = json!({});
        h.outcome.failed.insert("unreachable".into());
        h.outcome.added.insert("unreachable".into());
        let mut session = RefreshSession {
            store: &repo,
            epoch: 4,
            profile: "work",
            actor: &viewer,
            host: &mut h,
            refreshes: &mut owner,
        };
        let e = session
            .reload_mcp(&json!({"session_id":root(),"always":true}))
            .unwrap_err();
        if matches!(case, "opted" | "rejected") {
            assert_eq!(e.reason, "mcp_servers_unavailable");
            assert_eq!(e.field.as_deref(), Some("mcp_servers"));
            let text = e.detail.unwrap();
            assert!(text.contains("unreachable"));
            assert!(text.starts_with(if case == "opted" {
                "confirm prompt now off"
            } else {
                "confirm prompt still on"
            }));
            assert_eq!(h.times("cache"), 1);
        } else {
            assert_eq!(
                e.reason,
                if case == "failed" {
                    "failed"
                } else {
                    "permission_denied"
                }
            );
            assert_eq!(h.times("save"), 0);
            assert_eq!(h.times("cache"), 0);
        }
        assert_eq!(compaction::counters(&db, &root()).1, 0);
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn deny() {
                check($x0, $x1, "deny")
            }
            #[test]
            fn second() {
                check($x0, $x1, "second")
            }
            #[test]
            fn failed() {
                check($x0, $x1, "failed")
            }
            #[test]
            fn opted() {
                check($x0, $x1, "opted")
            }
            #[test]
            fn rejected() {
                check($x0, $x1, "rejected")
            }
            #[test]
            fn detached() {
                check($x0, $x1, "detached")
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod gui {
                use super::*;
                axis2!($x0, "gui");
            }
            mod cli {
                use super::*;
                axis2!($x0, "cli");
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
mod invalid_selection {
    use super::*;
    fn check(depth: usize, source: &str, kind: &str, case: &str) {
        let (db, repo, _) = ready(depth, source, false);
        let mut h = driver();
        let mut owner = Refreshes::default();
        h.fail = "selection";
        let mut state = reset::saved(&db);
        let mut cfg = config(&db);
        let name = if case == "alias" { "mcp-x" } else { "x" };
        cfg["mcp_servers"] = json!({"x":{"enabled":case!="disabled","command":"existing"}});
        state["policy"]["request_json"] = json!(json!({"toolsets":[name,"absent"]}).to_string());
        state["policy"]["config_json"] = json!(cfg.to_string());
        state["policy"]["toolsets"] = json!(["absent", name]);
        reset::save(&db, &state);
        let before = stored(&db);
        let result = refresh_once(
            &repo,
            &mut h,
            &mut owner,
            if kind == "full" {
                RefreshMode::Resume
            } else {
                RefreshMode::Mcp
            },
        )
        .unwrap();
        assert_eq!(result, (kind == "full").then_some(1));
        assert_eq!(config(&db)["mcp_servers"], cfg["mcp_servers"]);
        assert_eq!(stored(&db)["toolsets"], before["toolsets"]);
        if kind == "full" {
            assert!(!h.replaced.unwrap().servers);
            assert_eq!(config(&db)["max_turns"], 12)
        } else {
            assert_eq!(stored(&db), before)
        }
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn disabled() {
                check($x0, $x1, $x2, "disabled")
            }
            #[test]
            fn alias() {
                check($x0, $x1, $x2, "alias")
            }
            #[test]
            fn removed() {
                check($x0, $x1, $x2, "removed")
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
            mod tui {
                use super::*;
                axis2!($x0, "tui");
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
