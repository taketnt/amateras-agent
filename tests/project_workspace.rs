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
mod moves {
    use super::*;
    fn check(depth: usize, source: &str, kind: &str, git: &str) {
        let (db, repo, target) = ready(depth, source, false);
        let mut projects = projects();
        let who = actor(&["read", "control"]);
        let mut changes = TurnChanges::new(&who, 4, &root()).unwrap();
        let branch = matches!(git, "both" | "branch").then_some("topic");
        let base = matches!(git, "only_root" | "both").then_some("repo");
        let mut h = Owner {
            git: (branch.map(str::to_owned), base.map(str::to_owned)),
            ..Default::default()
        };
        let before = stored(&db);
        let original = rows(&db, &target);
        let mut id = nonce();
        admit(&db, &target, "started", Some(1));
        {
            let mut s = changes.bind(&repo, 4, &who, &mut h, &mut id).unwrap();
            let result = s
                .desktop_project(&mut projects, turn(), &switch("Gateway"))
                .unwrap();
            assert_eq!(result["moved"], "pending", "{result}");
            assert_eq!(result["primary_path"], cwd("gateway"));
            let list = s
                .desktop_project(&mut projects, turn(), &json!({"action":"list"}))
                .unwrap();
            assert_eq!(
                list["active_id"],
                db::get_active_id(&projects).unwrap().unwrap()
            );
            let next = match kind {
                "replace" => "Tests",
                "cancel" => "Here",
                "repeat" => "Gateway",
                "absent" => "Missing",
                "unknown" => "Unknown",
                "empty" => "Empty",
                _ => "",
            };
            if !next.is_empty() {
                let v = s
                    .desktop_project(&mut projects, turn(), &switch(next))
                    .unwrap();
                match kind {
                    "absent" | "empty" => {
                        assert_eq!(v["moved"], false);
                        assert_eq!(v["id"], db::get_active_id(&projects).unwrap().unwrap())
                    }
                    "unknown" => assert_eq!(v["success"], false),
                    "cancel" => assert_eq!(v["moved"], true),
                    _ => assert_eq!(v["moved"], "pending"),
                }
            }
        }
        if kind == "explicit" {
            changes.clear_workspace()
        }
        assert_eq!(stored(&db), before);
        assert!(h.events.is_empty());
        finish(&db);
        let folder = if kind == "replace" {
            "tests"
        } else {
            "gateway"
        };
        let canceled = matches!(kind, "cancel" | "explicit");
        assert_eq!(
            changes.pending_workspace(),
            (!canceled).then_some(cwd(folder)).as_deref()
        );
        let r = changes
            .bind(&repo, 4, &who, &mut h, &mut id)
            .unwrap()
            .before_claim(false)
            .unwrap();
        assert_eq!(r.applied.len(), usize::from(!canceled));
        assert!(changes.pending_workspace().is_none());
        assert_eq!(rows(&db, &target), original);
        if canceled {
            assert_eq!(stored(&db), before);
            assert!(h.events.is_empty());
            return;
        }
        let result = &r.applied[0];
        assert_eq!(result["operation"], "workspace");
        assert_eq!(result["cwd"], cwd(folder));
        assert_eq!(result["branch"], json!(branch));
        assert_eq!(result["git_repo_root"], json!(base));
        let term: Value =
            serde_json::from_str(stored(&db)["terminal_json"].as_str().unwrap()).unwrap();
        assert_eq!(term, json!({"TERMINAL_CWD":cwd(folder),"KEEP":"yes"}));
        let n:i64=db.query_row("SELECT count(*) FROM sessions WHERE cwd=? AND git_branch IS ? AND git_repo_root IS ? AND git_metadata_generation=1",params![cwd(folder),branch,base],|r|r.get(0)).unwrap();
        assert_eq!(n, depth as i64 + 1);
        assert_eq!(count(&h, "terminal"), 1);
        assert_eq!(h.published, stored(&db));
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn plain() {
                check($x0, $x1, $x2, "plain")
            }
            #[test]
            fn branch() {
                check($x0, $x1, $x2, "branch")
            }
            #[test]
            fn only_root() {
                check($x0, $x1, $x2, "only_root")
            }
            #[test]
            fn both() {
                check($x0, $x1, $x2, "both")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod single {
                use super::*;
                axis3!($x0, $x1, "single");
            }
            mod replace {
                use super::*;
                axis3!($x0, $x1, "replace");
            }
            mod cancel {
                use super::*;
                axis3!($x0, $x1, "cancel");
            }
            mod repeat {
                use super::*;
                axis3!($x0, $x1, "repeat");
            }
            mod absent {
                use super::*;
                axis3!($x0, $x1, "absent");
            }
            mod unknown {
                use super::*;
                axis3!($x0, $x1, "unknown");
            }
            mod empty {
                use super::*;
                axis3!($x0, $x1, "empty");
            }
            mod explicit {
                use super::*;
                axis3!($x0, $x1, "explicit");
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
mod isolation {
    use super::*;
    fn check(depth: usize, source: &str, case: &str) {
        let (db, repo, _) = ready(depth, source, false);
        let mut projects = projects();
        let prior = db::get_active_id(&projects).unwrap();
        let who = actor(&["read", "control"]);
        let mut changes = TurnChanges::new(&who, 4, &root()).unwrap();
        let mut h = Owner {
            revoked: case == "denied",
            ..Default::default()
        };
        let mut id = nonce();
        let mut task = turn();
        match case {
            "child" => task.calling_task = "child",
            "empty_task" => {
                task.calling_task = "";
                task.owner_task = ""
            }
            "profile" => {
                projects
                    .execute("UPDATE temp.project_context SET profile='another'", [])
                    .unwrap();
            }
            _ => {}
        }
        let viewer = match case {
            "read_only" => actor(&["read"]),
            "detached" => actor(&["control"]),
            _ => actor(&["read", "control"]),
        };
        let r = changes
            .bind(
                &repo,
                if case == "wrong_epoch" { 5 } else { 4 },
                &viewer,
                &mut h,
                &mut id,
            )
            .and_then(|mut s| s.desktop_project(&mut projects, task, &switch("Tests")));
        if case == "valid" {
            let moved = matches!(source, "gui" | "tui");
            assert_eq!(
                r.unwrap()["moved"],
                if moved {
                    json!("pending")
                } else {
                    json!(false)
                }
            );
            assert_eq!(changes.pending_workspace().is_some(), moved);
            assert_eq!(db::get_active_id(&projects).unwrap() == prior, moved)
        } else {
            assert_eq!(
                r.unwrap_err().reason,
                if case == "wrong_epoch" {
                    "stale_epoch"
                } else {
                    "permission_denied"
                }
            );
            assert!(changes.pending_workspace().is_none());
            projects
                .execute("UPDATE temp.project_context SET profile='work'", [])
                .unwrap();
            assert_eq!(db::get_active_id(&projects).unwrap(), prior)
        }
        assert!(h.events.is_empty());
        assert_eq!(compaction::counters(&db, &root()).0, 0);
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn child() {
                check($x0, $x1, "child")
            }
            #[test]
            fn empty_task() {
                check($x0, $x1, "empty_task")
            }
            #[test]
            fn profile() {
                check($x0, $x1, "profile")
            }
            #[test]
            fn denied() {
                check($x0, $x1, "denied")
            }
            #[test]
            fn wrong_epoch() {
                check($x0, $x1, "wrong_epoch")
            }
            #[test]
            fn read_only() {
                check($x0, $x1, "read_only")
            }
            #[test]
            fn detached() {
                check($x0, $x1, "detached")
            }
            #[test]
            fn valid() {
                check($x0, $x1, "valid")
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
            mod cli {
                use super::*;
                axis2!($x0, "cli");
            }
            mod acp {
                use super::*;
                axis2!($x0, "acp");
            }
            mod tool {
                use super::*;
                axis2!($x0, "tool");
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
