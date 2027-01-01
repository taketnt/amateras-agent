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
#[path = "transfer/turn_changes.rs"]
pub mod changes;
use changes::*;
mod commands {
    use super::*;
    fn check(depth: usize, level: &str, mode: &str, timing: &str) {
        let (db, repo, target) = ready(depth, "tui", mode == "isolated");
        let mut h = Owner {
            persistent: true,
            ..Default::default()
        };
        let viewer = actor(&["read", "control"]);
        let mut c = TurnChanges::new(&viewer, 4, &root()).unwrap();
        let mut id = nonce();
        if timing != "immediate" {
            admit(
                &db,
                &target,
                if timing == "running" {
                    "started"
                } else {
                    "unknown"
                },
                Some(1),
            );
        }
        let original = stored(&db);
        let text = match level {
            "padded" => "  HIGH ",
            "reset" => " Reset ",
            _ => level,
        };
        let status = c
            .bind(&repo, 4, &viewer, &mut h, &mut id)
            .unwrap()
            .reasoning(text, mode == "global")
            .unwrap();
        let normalized = text.trim().to_ascii_lowercase();
        if matches!(level, "unknown" | "display") || level == "reset" && mode == "global" {
            assert_eq!(status, CommandStatus::Ignored);
            assert!(h.events.is_empty());
            assert_eq!(original, stored(&db));
            assert!(c.pending_reasoning().is_none());
            return;
        }
        if timing == "immediate" {
            assert_eq!(status, CommandStatus::Applied)
        } else {
            assert_eq!(status, CommandStatus::Pending);
            assert_eq!(original, stored(&db));
            assert!(h.events.is_empty());
            let change = c.pending_reasoning().unwrap();
            assert_eq!(change.principal, "owner");
            assert_eq!(change.session, root());
            assert_eq!(
                change.effort.as_deref(),
                (level != "reset").then_some(normalized.as_str())
            );
            let err = c
                .bind(&repo, 4, &viewer, &mut h, &mut id)
                .unwrap()
                .before_claim(false)
                .unwrap_err();
            assert_eq!(
                err.reason,
                if timing == "running" {
                    "session_busy"
                } else {
                    "unknown_execution"
                }
            );
            assert!(c.pending_reasoning().is_some());
            finish(&db);
            let r = c
                .bind(&repo, 4, &viewer, &mut h, &mut id)
                .unwrap()
                .before_claim(false)
                .unwrap();
            assert_eq!(r.applied.len(), 1);
            assert_eq!(r.applied[0]["operation"], "reasoning");
        }
        let cfg = config(&db);
        assert_eq!(cfg["session_pins"]["reasoning"], level != "reset");
        if level == "reset" {
            assert_eq!(
                cfg["agent"]["reasoning_effort"],
                if mode == "isolated" {
                    Value::Null
                } else {
                    json!("medium")
                }
            )
        } else {
            assert_eq!(cfg["agent"]["reasoning_effort"], normalized);
            assert!(cfg["agent"].get("reasoning_overrides").is_none())
        }
        assert_eq!(count(&h, "commit"), 1);
        assert_eq!(count(&h, "reasoning"), 1);
        assert_eq!(h.published, stored(&db));
        assert!(c.pending_reasoning().is_none());
        assert!(deferred(&db).is_null());
        assert!(c
            .bind(&repo, 4, &viewer, &mut h, &mut id)
            .unwrap()
            .before_claim(false)
            .unwrap()
            .applied
            .is_empty());
        assert_eq!(count(&h, "commit"), 1)
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn immediate() {
                check($x0, $x1, $x2, "immediate")
            }
            #[test]
            fn running() {
                check($x0, $x1, $x2, "running")
            }
            #[test]
            fn uncertain() {
                check($x0, $x1, $x2, "uncertain")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod scope {
                use super::*;
                axis3!($x0, $x1, "scope");
            }
            mod global {
                use super::*;
                axis3!($x0, $x1, "global");
            }
            mod isolated {
                use super::*;
                axis3!($x0, $x1, "isolated");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod none {
                use super::*;
                axis2!($x0, "none");
            }
            mod disabled {
                use super::*;
                axis2!($x0, "disabled");
            }
            mod minimal {
                use super::*;
                axis2!($x0, "minimal");
            }
            mod low {
                use super::*;
                axis2!($x0, "low");
            }
            mod medium {
                use super::*;
                axis2!($x0, "medium");
            }
            mod high {
                use super::*;
                axis2!($x0, "high");
            }
            mod xhigh {
                use super::*;
                axis2!($x0, "xhigh");
            }
            mod max {
                use super::*;
                axis2!($x0, "max");
            }
            mod ultra {
                use super::*;
                axis2!($x0, "ultra");
            }
            mod persistent {
                use super::*;
                axis2!($x0, "persistent");
            }
            mod reset {
                use super::*;
                axis2!($x0, "reset");
            }
            mod padded {
                use super::*;
                axis2!($x0, "padded");
            }
            mod display {
                use super::*;
                axis2!($x0, "display");
            }
            mod unknown {
                use super::*;
                axis2!($x0, "unknown");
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
mod rejection {
    use super::*;
    fn check(depth: usize, kind: &str, mode: &str, order: &str) {
        let (db, repo, target) = ready(depth, "gui", false);
        let mut h = Owner::default();
        let viewer = actor(&["read", "control"]);
        let mut c = TurnChanges::new(&viewer, 4, &root()).unwrap();
        let mut id = nonce();
        let result =
            json!({"failure_reason":if kind=="unrelated"{"other"}else{"persistent_rejected"}});
        let current = match kind {
            "disabled" => json!({"enabled":false,"effort":"persistent"}),
            "different" => json!({"effort":"medium"}),
            "missing" => json!({}),
            _ => json!({"effort":" Persistent "}),
        };
        admit(&db, &target, "started", Some(1));
        if order == "pending" {
            c.bind(&repo, 4, &viewer, &mut h, &mut id)
                .unwrap()
                .reasoning("max", false)
                .unwrap();
        }
        c.rejected_persistent(&result, &current, mode == "inherit");
        if order == "newer" {
            c.bind(&repo, 4, &viewer, &mut h, &mut id)
                .unwrap()
                .reasoning("max", false)
                .unwrap();
        }
        finish(&db);
        let r = c
            .bind(&repo, 4, &viewer, &mut h, &mut id)
            .unwrap()
            .before_claim(false)
            .unwrap();
        if order == "empty" && kind != "valid" {
            assert!(r.applied.is_empty());
            assert_eq!(config(&db)["agent"]["reasoning_effort"], "low");
            return;
        }
        assert_eq!(r.applied.len(), 1);
        assert_eq!(
            config(&db)["agent"]["reasoning_effort"],
            if order == "empty" { "medium" } else { "max" }
        );
        assert_eq!(
            config(&db)["session_pins"]["reasoning"],
            order != "empty" || mode == "explicit"
        );
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn empty() {
                check($x0, $x1, $x2, "empty")
            }
            #[test]
            fn pending() {
                check($x0, $x1, $x2, "pending")
            }
            #[test]
            fn newer() {
                check($x0, $x1, $x2, "newer")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod inherit {
                use super::*;
                axis3!($x0, $x1, "inherit");
            }
            mod explicit {
                use super::*;
                axis3!($x0, $x1, "explicit");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod valid {
                use super::*;
                axis2!($x0, "valid");
            }
            mod disabled {
                use super::*;
                axis2!($x0, "disabled");
            }
            mod different {
                use super::*;
                axis2!($x0, "different");
            }
            mod missing {
                use super::*;
                axis2!($x0, "missing");
            }
            mod unrelated {
                use super::*;
                axis2!($x0, "unrelated");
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
