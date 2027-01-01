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
mod combined {
    use super::*;
    fn check(depth: usize, source: &str, kind: &str, case: &str) {
        let (db, repo, target) = ready(depth, source, false);
        let mut projects = projects();
        let mut h = Owner {
            persistent: true,
            ..Default::default()
        };
        let viewer = actor(&["read", "control"]);
        let mut c = TurnChanges::new(&viewer, 4, &root()).unwrap();
        let mut id = nonce();
        let before = stored(&db);
        let mut resolved =
            json!({"new_model":"bare","target_provider":"test","secret":"not-visible"});
        if kind == "alias" {
            resolved["resolved_via_alias"] = json!("named")
        }
        if kind == "alternate" {
            resolved["target_provider"] = json!("remote")
        }
        let effort = match kind {
            "inline" => "max",
            "persistent" => "persistent",
            _ => "",
        };
        admit(&db, &target, "started", Some(1));
        {
            let mut s = c.bind(&repo, 4, &viewer, &mut h, &mut id).unwrap();
            assert_eq!(s.reasoning("high", false).unwrap(), CommandStatus::Pending);
            assert_eq!(
                s.desktop_project(&mut projects, turn(), &switch("Gateway"))
                    .unwrap()["moved"],
                "pending"
            );
            let result = s.model(&resolved, effort).unwrap();
            assert_eq!(result["status"], "deferred");
            assert_eq!(
                result["model"],
                if kind == "alias" { "named" } else { "bare" }
            );
        }
        assert_eq!(before, stored(&db));
        assert!(h.events.is_empty());
        let slot = deferred(&db);
        assert!(!slot.to_string().contains("not-visible"));
        assert_eq!(slot["payload"]["provider"], resolved["target_provider"]);
        match case {
            "supersede" => {
                queue(&repo, &mut h, &request("medium", "later")).unwrap();
            }
            "guarded" => h.warnings = vec![json!({"kind":"cost","message":"Verify"})],
            "refused" => h.route = Some(json!({})),
            "retry" => {
                let mut s = c.bind(&repo, 4, &viewer, &mut h, &mut id).unwrap();
                assert_eq!(s.before_claim(false).unwrap_err().reason, "session_busy");
                assert_eq!(deferred(&db), slot);
                assert!(c.pending_reasoning().is_some());
                assert!(c.pending_workspace().is_some());
            }
            "clear" => {
                c.clear_reasoning();
                c.clear_workspace();
            }
            _ => {}
        }
        finish(&db);
        let report = c
            .bind(&repo, 4, &viewer, &mut h, &mut id)
            .unwrap()
            .before_claim(false)
            .unwrap();
        if case != "clear" {
            assert_eq!(report.applied.len(), 2);
            assert_eq!(report.applied[0]["operation"], "reasoning");
            assert_eq!(report.applied[1]["operation"], "workspace");
            assert_eq!(report.applied[0]["revision"], 1);
            assert_eq!(report.applied[1]["revision"], 2);
            assert_eq!(stored(&db)["cwd"], cwd("gateway"));
        } else {
            assert!(report.applied.is_empty());
            assert_eq!(stored(&db)["cwd"], before["cwd"])
        }
        let selected = !matches!(case, "guarded" | "refused");
        if selected {
            assert!(report.notifications.is_empty());
            assert_eq!(
                stored(&db)["model"],
                if kind == "alias" { "named" } else { "bare" }
            );
            assert_eq!(
                config(&db)["model"]["provider"],
                resolved["target_provider"]
            );
        } else {
            assert_eq!(stored(&db)["model"], "chosen");
            assert_eq!(
                report.notifications[0]["status"],
                if case == "guarded" {
                    "confirmation_required"
                } else {
                    "refused"
                }
            );
        }
        assert_eq!(
            config(&db)["agent"]["reasoning_effort"],
            if case == "supersede" {
                "medium"
            } else if selected && !effort.is_empty() {
                effort
            } else if case == "clear" {
                "low"
            } else {
                "high"
            }
        );
        assert_eq!(deferred(&db).is_object(), case == "guarded");
        assert!(c.pending_workspace().is_none());
        assert!(c.pending_reasoning().is_none());
        let commits = count(&h, "commit");
        assert_eq!(
            commits,
            report.applied.len() + usize::from(selected) + usize::from(case == "supersede")
        );
        assert_eq!(compaction::counters(&db, &root()).0, commits as i64);
        c.bind(&repo, 4, &viewer, &mut h, &mut id)
            .unwrap()
            .before_claim(false)
            .unwrap();
        assert_eq!(count(&h, "commit"), commits);
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn normal() {
                check($x0, $x1, $x2, "normal")
            }
            #[test]
            fn supersede() {
                check($x0, $x1, $x2, "supersede")
            }
            #[test]
            fn guarded() {
                check($x0, $x1, $x2, "guarded")
            }
            #[test]
            fn refused() {
                check($x0, $x1, $x2, "refused")
            }
            #[test]
            fn retry() {
                check($x0, $x1, $x2, "retry")
            }
            #[test]
            fn clear() {
                check($x0, $x1, $x2, "clear")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod plain {
                use super::*;
                axis3!($x0, $x1, "plain");
            }
            mod alias {
                use super::*;
                axis3!($x0, $x1, "alias");
            }
            mod alternate {
                use super::*;
                axis3!($x0, $x1, "alternate");
            }
            mod inline {
                use super::*;
                axis3!($x0, $x1, "inline");
            }
            mod persistent {
                use super::*;
                axis3!($x0, $x1, "persistent");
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
mod repair {
    use super::*;
    fn check(depth: usize, kind: &str, case: &str) {
        let (db, repo, target) = ready(depth, "gui", false);
        let mut h = Owner {
            fail: "publish",
            ..Default::default()
        };
        let viewer = actor(&["read", "control"]);
        let mut c = TurnChanges::new(&viewer, 4, &root()).unwrap();
        let mut id = nonce();
        let mut s = c.bind(&repo, 4, &viewer, &mut h, &mut id).unwrap();
        let e = match kind {
            "model" => s.model(&json!({"new_model":"mine"}), "medium").unwrap_err(),
            "reasoning" => s.reasoning("max", false).unwrap_err(),
            _ => {
                admit(&db, &target, "started", Some(1));
                s.desktop_project(&mut projects(), turn(), &switch("Gateway"))
                    .unwrap();
                finish(&db);
                s.before_claim(false).unwrap_err()
            }
        };
        assert_eq!(e.reason, "offline");
        assert_eq!(count(&h, "commit"), 1);
        assert_eq!(compaction::counters(&db, &root()).0, 1);
        if case == "repeated" || case == "revoked" {
            h.revoked = case == "revoked";
            let e = c
                .bind(&repo, 4, &viewer, &mut h, &mut id)
                .unwrap()
                .before_claim(false)
                .unwrap_err();
            assert_eq!(
                e.reason,
                if h.revoked {
                    "permission_denied"
                } else {
                    "offline"
                }
            );
            h.revoked = false;
        }
        if case == "newer" {
            let mut p = request("other", "next");
            p["expected_generation"] = json!(1);
            p["expected_revision"] = json!(1);
            run(&repo, &mut Owner::default(), &p).unwrap();
        }
        h.fail = "";
        let before = stored(&db);
        let events = count(&h, "evict");
        for _ in 0..2 {
            let report = c
                .bind(&repo, 4, &viewer, &mut h, &mut id)
                .unwrap()
                .before_claim(false)
                .unwrap();
            assert!(report.applied.is_empty());
        }
        assert_eq!(count(&h, "commit"), 1);
        assert_eq!(count(&h, "evict"), events + usize::from(case != "newer"));
        assert_eq!(before, stored(&db));
        if case != "newer" {
            assert_eq!(h.published, before)
        }
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn once() {
                check($x0, $x1, "once")
            }
            #[test]
            fn repeated() {
                check($x0, $x1, "repeated")
            }
            #[test]
            fn newer() {
                check($x0, $x1, "newer")
            }
            #[test]
            fn revoked() {
                check($x0, $x1, "revoked")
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
mod contention {
    use super::*;
    fn check(depth: usize, bumps: &str, effort: &str) {
        let (db, repo, _) = ready(depth, "tui", false);
        let remaining = std::rc::Rc::new(std::cell::Cell::new(match bumps {
            "one" => 1,
            "two" => 2,
            _ => 3,
        }));
        let left = remaining.clone();
        let connection = db.clone();
        let mut h = Owner {
            persistent: true,
            during: Some(Box::new(move || {
                if left.get() > 0 {
                    left.set(left.get() - 1);
                    connection
                        .execute(
                            "UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id=?",
                            [root()],
                        )
                        .unwrap();
                }
            })),
            ..Default::default()
        };
        let viewer = actor(&["read", "control"]);
        let mut c = TurnChanges::new(&viewer, 4, &root()).unwrap();
        let mut id = nonce();
        let status = c
            .bind(&repo, 4, &viewer, &mut h, &mut id)
            .unwrap()
            .reasoning(effort, false)
            .unwrap();
        assert_eq!(remaining.get(), 0);
        assert_eq!(
            status,
            if bumps == "three" {
                CommandStatus::Pending
            } else {
                CommandStatus::Applied
            }
        );
        c.bind(&repo, 4, &viewer, &mut h, &mut id)
            .unwrap()
            .before_claim(false)
            .unwrap();
        assert_eq!(count(&h, "commit"), 1);
        assert_eq!(
            count(&h, "release"),
            match bumps {
                "one" => 1,
                "two" => 2,
                _ => 3,
            }
        );
        assert_eq!(
            config(&db)["agent"]["reasoning_effort"],
            if effort == "reset" { "medium" } else { effort }
        );
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn low() {
                check($x0, $x1, "low")
            }
            #[test]
            fn reset() {
                check($x0, $x1, "reset")
            }
            #[test]
            fn persistent() {
                check($x0, $x1, "persistent")
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod one {
                use super::*;
                axis2!($x0, "one");
            }
            mod two {
                use super::*;
                axis2!($x0, "two");
            }
            mod three {
                use super::*;
                axis2!($x0, "three");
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
