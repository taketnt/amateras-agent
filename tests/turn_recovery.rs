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
#[path = "transfer/temp.rs"]
mod temp;
mod vanished {
    use super::*;
    fn check(depth: usize, source: &str, mode: &str, other: &str) {
        let (db, repo, target) = ready(depth, source, false);
        let mut h = Owner::default();
        let viewer = actor(&["read", "control"]);
        let mut c = TurnChanges::new(&viewer, 4, &root()).unwrap();
        let mut id = nonce();
        let tmp = temp::Temp::new();
        let path = tmp.0.join("移動先");
        std::fs::create_dir(&path).unwrap();
        let mut projects = projects();
        admit(&db, &target, "started", Some(1));
        let before = stored(&db);
        let mut s = c.bind(&repo, 4, &viewer, &mut h, &mut id).unwrap();
        let v = s
            .desktop_project(
                &mut projects,
                turn(),
                &json!({"action":"create","name":"Temporary","path":path}),
            )
            .unwrap();
        assert_eq!(v["success"], true);
        assert_eq!(
            s.desktop_project(&mut projects, turn(), &switch("Temporary"))
                .unwrap()["moved"],
            "pending"
        );
        std::fs::remove_dir(&path).unwrap();
        match mode {
            "file" => std::fs::write(&path, "not a folder").unwrap(),
            "replaced" => {
                s.desktop_project(&mut projects, turn(), &switch("Tests"))
                    .unwrap();
            }
            _ => {}
        }
        let model = matches!(other, "model" | "both");
        let reasoning = matches!(other, "reasoning" | "both");
        if model {
            s.model(&json!({"new_model":"next"}), "").unwrap();
        }
        if reasoning {
            s.reasoning("medium", false).unwrap();
        }
        finish(&db);
        let report = s.before_claim(false).unwrap();
        let moved = mode == "replaced";
        assert_eq!(report.refused.len(), usize::from(!moved));
        if !moved {
            assert_eq!(report.refused[0]["operation"], "workspace");
            assert_eq!(report.refused[0]["reason"], "invalid_params")
        }
        assert_eq!(
            stored(&db)["cwd"],
            if moved {
                json!(cwd("tests"))
            } else {
                before["cwd"].clone()
            }
        );
        assert_eq!(stored(&db)["model"], if model { "next" } else { "chosen" });
        assert_eq!(
            config(&db)["agent"]["reasoning_effort"],
            if reasoning { "medium" } else { "low" }
        );
        assert_eq!(
            count(&h, "commit"),
            usize::from(model) + usize::from(reasoning) + usize::from(moved)
        );
        assert!(c.pending_workspace().is_none());
        assert!(deferred(&db).is_null());
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn alone() {
                check($x0, $x1, $x2, "alone")
            }
            #[test]
            fn model() {
                check($x0, $x1, $x2, "model")
            }
            #[test]
            fn reasoning() {
                check($x0, $x1, $x2, "reasoning")
            }
            #[test]
            fn both() {
                check($x0, $x1, $x2, "both")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod removed {
                use super::*;
                axis3!($x0, $x1, "removed");
            }
            mod file {
                use super::*;
                axis3!($x0, $x1, "file");
            }
            mod replaced {
                use super::*;
                axis3!($x0, $x1, "replaced");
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
mod guard {
    use super::*;
    fn check(depth: usize, kind: &str, case: &str) {
        let (db, repo, _) = ready(depth, "tui", false);
        let mut h = Owner::default();
        let viewer = actor(&["read", "control"]);
        let mut c = TurnChanges::new(&viewer, 4, &root()).unwrap();
        let mut id = || match case {
            "blank" => " ".into(),
            "too_long" => "x".repeat(1025),
            _ => "unique".into(),
        };
        let mut execute = |host: &mut Owner| {
            let host_has_committed = count(host, "commit") > 0;
            let mut s = c.bind(&repo, 4, &viewer, host, &mut id)?;
            match kind {
                "workspace" => {
                    s.desktop_project(
                        &mut projects(),
                        turn(),
                        &switch(if host_has_committed {
                            "Gateway"
                        } else {
                            "Tests"
                        }),
                    )?;
                    s.before_claim(false)?;
                }
                "model" => {
                    s.model(&json!({"new_model":"next"}), "")?;
                }
                _ => {
                    s.reasoning("medium", false)?;
                }
            }
            Ok::<(), AuthorityRefusal>(())
        };
        match case {
            "stored_epoch" => {
                db.execute("UPDATE runtime_epoch SET epoch=7", []).unwrap();
            }
            "revoked" => h.revoked = true,
            "conflict" => execute(&mut h).unwrap(),
            _ => {}
        }
        let before = stored(&db);
        let generation = compaction::counters(&db, &root());
        let error = execute(&mut h).unwrap_err();
        assert_eq!(
            error.reason,
            match case {
                "stored_epoch" => "stale_epoch",
                "revoked" => "permission_denied",
                _ => "admission_conflict",
            }
        );
        assert_eq!(stored(&db), before);
        assert_eq!(generation, compaction::counters(&db, &root()));
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn stored_epoch() {
                check($x0, $x1, "stored_epoch")
            }
            #[test]
            fn revoked() {
                check($x0, $x1, "revoked")
            }
            #[test]
            fn conflict() {
                check($x0, $x1, "conflict")
            }
            #[test]
            fn blank() {
                check($x0, $x1, "blank")
            }
            #[test]
            fn too_long() {
                check($x0, $x1, "too_long")
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod model {
                use super::*;
                axis2!($x0, "model");
            }
            mod reasoning {
                use super::*;
                axis2!($x0, "reasoning");
            }
            mod workspace {
                use super::*;
                axis2!($x0, "workspace");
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
