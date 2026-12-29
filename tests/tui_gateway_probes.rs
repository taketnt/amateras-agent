use amateras_agent::tui_gateway::{
    git_probe::{probe_env, GitProbe},
    hosted_room_lease_keeper::LeaseKeeper,
};
use std::{process::Command, time::Duration};

#[test]
fn a_lost_lease_fences_the_turn() {
    let keeper = LeaseKeeper::start(
        0u32,
        |lease| {
            if *lease < 2 {
                Ok(lease + 1)
            } else {
                Err("stale")
            }
        },
        |error| *error == "stale",
        Duration::from_millis(5),
    )
    .unwrap();
    for _ in 0..400 {
        if keeper.lease() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(keeper.lease(), 2);
    assert_eq!(keeper.renew_now(), Err("stale"));
}

#[test]
fn probe_environment_drops_inherited_git_settings() {
    let base = [
        ("GIT_DIR", "/elsewhere"),
        ("GIT_CONFIG_PARAMETERS", "'core.fsmonitor=evil'"),
        ("HOME", "/h"),
    ];
    let env = probe_env(base.map(|(k, v)| (k.to_owned(), v.to_owned())));
    assert!(!env.contains_key("GIT_DIR") && !env.contains_key("GIT_CONFIG_PARAMETERS"));
    assert_eq!(env["HOME"], "/h");
    assert_eq!(env["GIT_CONFIG_KEY_2"], "core.fsmonitor");
    assert_eq!(env["GIT_CONFIG_VALUE_2"], "false");
}

#[test]
fn linked_worktrees_fold_into_the_main_checkout() {
    let base = std::env::temp_dir().join(format!("amateras-probe-{}", std::process::id()));
    std::fs::create_dir_all(base.join("main")).unwrap();
    let base = std::fs::canonicalize(base).unwrap();
    let path = |name: &str| base.join(name).to_string_lossy().into_owned();
    let (main, linked) = (path("main"), path("linked"));
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args([
                "-C",
                &main,
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap()
            .status;
        assert!(status.success(), "{args:?}");
    };
    let probe = GitProbe::default();
    assert_eq!(probe.resolve(&main), None);
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&["worktree", "add", "-q", &linked]);
    // The earlier miss is cached until invalidated.
    assert_eq!(probe.resolve(&main), None);
    probe.invalidate();
    probe.warm_roots([main.as_str(), linked.as_str(), " "]);
    assert!(probe.unsettled(&[main.clone(), linked.clone()]).is_empty());
    let roots = probe.resolve(&linked).unwrap();
    assert_eq!(
        (roots.repo_root, roots.worktree_root),
        (main.clone(), linked)
    );
    std::fs::remove_dir_all(base).unwrap();
}
