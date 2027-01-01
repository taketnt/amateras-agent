use amateras_agent::hermes_cli::{
    dashboard_auth::base::{Principal, Source},
    web_git::{Changes, Inventory},
    web_routers::git::GitDashboard,
    web_server_app::{App, Request},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

fn inventory() -> Inventory {
    Inventory::parse("dev\nmain\nfeature/api\n","origin/HEAD\norigin/main\norigin/feature/api\norigin/new\nother/try\n",
        "origin/new\t2024\ndev\t2023\norigin/main\t2022\nmain\t2021\n",
        "worktree /project\nHEAD abc\nbranch refs/heads/main\n\nworktree /project two\nbranch refs/heads/dev\nlocked reason\n\nworktree /other\ndetached\n",
        "origin/main","dev")
}
fn names(rows: &[Value]) -> Vec<&str> {
    rows.iter().map(|r| r["name"].as_str().unwrap()).collect()
}
mod refs {
    use super::*;
    #[test]
    fn worktrees() {
        let i = inventory();
        assert_eq!(i.worktrees.len(), 3);
        assert_eq!(
            i.worktrees[0],
            json!({"path":"/project","branch":"main","isMain":true,"detached":false,"locked":false})
        )
    }
    #[test]
    fn linked() {
        let i = inventory();
        assert_eq!(
            i.worktrees[1],
            json!({"path":"/project two","branch":"dev","isMain":false,"detached":false,"locked":true})
        )
    }
    #[test]
    fn detached() {
        let i = inventory();
        assert_eq!(i.worktrees[2]["branch"], Value::Null);
        assert_eq!(i.worktrees[2]["detached"], true)
    }
    #[test]
    fn headers() {
        let i = Inventory::parse(
            "",
            "",
            "",
            "branch refs/heads/bad\nlocked\nworktree /repo\nbranch refs/heads/user/main",
            "",
            "",
        );
        assert_eq!(i.worktrees.len(), 1);
        assert_eq!(i.worktrees[0]["branch"], "user/main");
        assert_eq!(i.worktrees[0]["locked"], false)
    }
    #[test]
    fn order() {
        let i = inventory();
        assert_eq!(
            names(&i.branches),
            ["dev", "main", "feature/api", "origin/new", "other/try"]
        )
    }
    #[test]
    fn local() {
        let i = inventory();
        assert_eq!(
            i.branches[1],
            json!({"name":"main","isRemote":false,"isDefault":true,"checkedOut":true,"worktreePath":"/project"})
        )
    }
    #[test]
    fn local_linked() {
        let i = inventory();
        assert_eq!(i.branches[0]["worktreePath"], "/project two");
        assert_eq!(i.branches[0]["isDefault"], false)
    }
    #[test]
    fn not_checked_out() {
        let i = inventory();
        assert_eq!(i.branches[2]["worktreePath"], Value::Null);
        assert_eq!(i.branches[2]["checkedOut"], false)
    }
    #[test]
    fn remote() {
        let i = inventory();
        assert_eq!(
            i.branches[3],
            json!({"name":"origin/new","isRemote":true,"isDefault":false,"checkedOut":false,"worktreePath":null})
        )
    }
    #[test]
    fn remote_aliases() {
        let i = Inventory::parse(
            "x",
            "origin/HEAD\nupstream/HEAD\norigin/HEADER\norigin/x",
            "",
            "",
            "",
            "",
        );
        assert_eq!(names(&i.branches), ["x", "origin/HEADER"])
    }
    #[test]
    fn remote_only() {
        let i = Inventory::parse("", "origin/master", "origin/master", "", "", "");
        assert!(i.branches.is_empty());
        assert_eq!(i.default_branch.as_deref(), Some("master"));
        assert_eq!(i.bases.len(), 1)
    }
    #[test]
    fn combined_order() {
        let i = inventory();
        assert_eq!(
            names(&i.bases),
            ["origin/new", "dev", "origin/main", "main"]
        )
    }
    #[test]
    fn origin_default() {
        let i = inventory();
        assert_eq!(
            i.bases[2],
            json!({"name":"origin/main","isDefault":true,"isRemote":true})
        );
        assert_eq!(i.bases[3]["isDefault"], false)
    }
    #[test]
    fn configured() {
        let i = Inventory::parse("main\ntrunk", "", "trunk\nmain", "", "", "trunk");
        assert_eq!(i.branches[1]["isDefault"], true);
        assert_eq!(i.bases[0]["isDefault"], true);
        assert_eq!(i.default_branch.as_deref(), Some("main"))
    }
    #[test]
    fn fallback() {
        let i = Inventory::parse("master\nmain", "", "master\nmain", "", "", "");
        assert_eq!(i.branches[1]["isDefault"], true);
        assert_eq!(i.default_branch.as_deref(), Some("main"))
    }
    #[test]
    fn master() {
        let i = Inventory::parse("master", "origin/main", "master", "", "", "");
        assert_eq!(i.bases[0]["isDefault"], true);
        assert_eq!(i.default_branch.as_deref(), Some("master"))
    }
    #[test]
    fn symbolic() {
        let i = Inventory::parse(
            "main\nrelease/next",
            "",
            "origin/release/next",
            "",
            "origin/release/next",
            "main",
        );
        assert_eq!(i.default_branch.as_deref(), Some("release/next"));
        assert_eq!(i.branches[1]["isDefault"], true)
    }
    #[test]
    fn no_trunk() {
        let i = Inventory::parse("dev", "", "dev", "", "", "");
        assert_eq!(i.branches[0]["isDefault"], false);
        assert!(i.default_branch.is_none())
    }
    #[test]
    fn blank() {
        let i = Inventory::parse(" \n\nmain\r\n", "", " \n", "", "", "");
        assert_eq!(names(&i.branches), ["main"]);
        assert!(i.bases.is_empty())
    }
    #[test]
    fn relative_probe() {
        assert!(Inventory::probe(Path::new(".")).worktrees.is_empty())
    }
    #[test]
    fn local_repository() {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&tmp).unwrap();
        let root = tmp.join(format!(
            "git-inventory-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let git = |args: &[&str]| {
            let result = Command::new("git")
                .current_dir(&root)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("HOME", &root)
                .env("TMPDIR", &root)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            )
        };
        git(&["init", "--template=", "--initial-branch=main"]);
        git(&[
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "user.name=Test",
            "commit",
            "--allow-empty",
            "-m",
            "Initial",
        ]);
        git(&["branch", "dev"]);
        let child = root.join("child");
        fs::create_dir(&child).unwrap();
        assert!(Inventory::probe(&child).branches.is_empty());
        let i = Inventory::probe(&root);
        assert_eq!(i.worktrees[0]["path"], json!(root));
        assert_eq!(i.worktrees[0]["branch"], "main");
        assert_eq!(i.branches.len(), 2);
        assert!(i
            .branches
            .iter()
            .any(|b| b["name"] == "main" && b["checkedOut"] == true));
        fs::remove_dir_all(root).unwrap()
    }
}
fn read(route: &str, profile: Option<&str>, data: Option<&Changes>) -> Result<Value, u16> {
    let origin = "https://app.example";
    let p = Principal {
        source: Source::Session,
        profile: profile.map(str::to_owned),
        user: "a".into(),
        provider: "local".into(),
        local_owner: false,
    };
    let target = format!("/api/git/{route}");
    let request = Request {
        method: "GET",
        target: &target,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: None,
        principal: Some(&p),
    };
    let i = inventory();
    let h = GitDashboard {
        root: Path::new("/home/me/project"),
        home: Path::new("/home/me"),
        profile: "default",
        inventory: &i,
        changes: data,
    };
    App::new(origin, "", 1024, "webapp")
        .unwrap()
        .dispatch(request, &[][..], &h)
}
fn get(op: &str) -> Value {
    read(&format!("{op}?path=~/project"), Some("default"), None).unwrap()
}
mod routes {
    use super::*;
    #[test]
    fn branches() {
        assert_eq!(get("branches"), json!({"branches":inventory().branches}))
    }
    #[test]
    fn bases() {
        assert_eq!(get("base-branches"), json!({"branches":inventory().bases}))
    }
    #[test]
    fn trees() {
        assert_eq!(get("worktrees"), json!({"worktrees":inventory().worktrees}))
    }
    #[test]
    fn absent() {
        assert_eq!(get("status"), Value::Null)
    }
    #[test]
    fn no_review() {
        assert_eq!(get("review/list"), json!({"files":[],"base":null}))
    }
    #[test]
    fn status() {
        let c = Changes::parse("? new\0", "", "", "", &Default::default(), None);
        assert_eq!(
            read("status?path=/home/me/project", None, Some(&c)).unwrap()["untracked"],
            1
        )
    }
    #[test]
    fn review() {
        let c = Changes::parse("? new\0", "", "", "", &Default::default(), None);
        assert_eq!(
            read(
                "review/list?path=~/project&scope=uncommitted",
                None,
                Some(&c)
            )
            .unwrap()["files"][0]["path"],
            "new"
        )
    }
    #[test]
    fn other_scope() {
        assert_eq!(
            read("review/list?path=~/project&scope=branch", None, None),
            Err(400)
        )
    }
    #[test]
    fn other_profile() {
        assert_eq!(
            read("branches?path=~/project", Some("other"), None),
            Err(403)
        )
    }
    #[test]
    fn other_folder() {
        assert_eq!(read("branches?path=~/project2", None, None), Err(403))
    }
    #[test]
    fn nested() {
        assert_eq!(read("branches?path=~/project/sub", None, None), Err(403))
    }
    #[test]
    fn traversal() {
        assert_eq!(
            read("worktrees?path=~/project/../project", None, None),
            Err(403)
        )
    }
    #[test]
    fn missing() {
        assert_eq!(read("worktrees", None, None), Err(422))
    }
    #[test]
    fn relative() {
        assert_eq!(read("branches?path=project", None, None), Err(400))
    }
    #[test]
    fn unrelated() {
        assert!(read("gh-auth", None, None).is_err())
    }
}
