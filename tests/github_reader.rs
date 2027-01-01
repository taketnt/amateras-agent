#![cfg(unix)]
use amateras_agent::hermes_cli::{
    github_pr_preview::{Budget, Previews, Reader, Reference},
    web_git::{GithubCli, PullReader, Repository},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
struct Fixture {
    home: PathBuf,
    executable: PathBuf,
    repo: Repository,
}
impl Fixture {
    fn new(script: &str) -> Self {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&parent).unwrap();
        let home = parent.join(format!(
            "gh-fixture-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home).unwrap();
        let executable = home.join("reader");
        fs::write(&executable, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            home,
            executable,
            repo: Repository::new("team", "project").unwrap(),
        }
    }
    fn program(&self) -> &str {
        self.executable.to_str().unwrap()
    }
    fn cli<'a>(&'a self, branch: &'a str) -> GithubCli<'a> {
        GithubCli::new(self.program(), &self.repo, branch, &self.home, None).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.home).unwrap()
    }
}
fn id() -> Reference {
    Reference::new("team", "project", "7").unwrap()
}
#[test]
fn login_args() {
    let f = Fixture::new(r#"[ "$*" = 'auth status --hostname github.com' ]"#);
    let r = f.cli("feature").auth();
    assert!(r.available && r.authenticated)
}
#[test]
fn profile_home() {
    let f = Fixture::new(
        r#"
        [ "$GH_CONFIG_DIR" = "$HOME/.config/gh" ]
        [ "$GH_CACHE_DIR" = "$HOME/.cache/gh" ]
        [ "$HOME/reader" = "$0" ]
    "#,
    );
    assert!(f.cli("feature").auth().authenticated)
}
#[test]
fn noninteractive() {
    let f = Fixture::new(
        r#"
        [ "$GH_HOST" = "github.com" ]
        [ "$GH_PROMPT_DISABLED" = "1" ]
        [ "$GH_NO_UPDATE_NOTIFIER" = "1" ]
        [ "$GH_NO_EXTENSION_UPDATE_NOTIFIER" = "1" ]
        [ "$NO_COLOR" = "1" ]
        if read -r line; then exit 1; fi
    "#,
    );
    assert!(f.cli("feature").auth().authenticated)
}
#[test]
fn explicit_token() {
    let f = Fixture::new(
        r#"
        [ "$GH_TOKEN" = fixture-only ]
        case "$*" in *fixture-only*) exit 1;; esac
    "#,
    );
    let cli = GithubCli::new(
        f.program(),
        &f.repo,
        "feature",
        &f.home,
        Some("fixture-only"),
    )
    .unwrap();
    assert!(cli.auth().authenticated)
}
#[test]
fn unavailable() {
    let f = Fixture::new("exit 0");
    fs::remove_file(&f.executable).unwrap();
    let login = f.cli("main").auth();
    assert!(!login.available && !login.authenticated)
}
#[test]
fn not_logged_in() {
    let f = Fixture::new("echo failure >&2; exit 1");
    let login = f.cli("main").auth();
    assert!(login.available && !login.authenticated)
}
#[test]
fn branch_args() {
    let f = Fixture::new(
        r#"
        [ "$#" -eq 8 ]
        [ "$1 $2 $3 $4" = "pr view --repo team/project" ]
        [ "$5 $6" = "--json url,state,number,headRefName" ]
        [ "$7" = "--" ]
        [ "$8" = "dev/test" ]
        echo '{"headRefName":"dev/test","number":7}'
    "#,
    );
    assert_eq!(f.cli("dev/test").current().unwrap()["number"], 7)
}
#[test]
fn no_shell_expansion() {
    let f = Fixture::new(
        r#"
        [ "$8" = 'dev;exit 1' ]
        echo '{"headRefName":"dev;exit 1","number":7}'
    "#,
    );
    assert_eq!(f.cli("dev;exit 1").current().unwrap()["number"], 7)
}
#[test]
fn branch_mismatch() {
    let f = Fixture::new(r#"echo '{"headRefName":"other","number":7}'"#);
    assert!(f.cli("main").current().is_none())
}
#[test]
fn detached() {
    let f = Fixture::new(r#"echo '{"headRefName":"","number":7}'"#);
    assert!(f.cli("").current().is_none())
}
#[test]
fn bad_response() {
    let f = Fixture::new("echo invalid");
    assert!(f.cli("main").current().is_none())
}
#[test]
fn failed_response() {
    let f = Fixture::new(r#"echo '{"headRefName":"main","number":7}'; exit 1"#);
    assert!(f.cli("main").current().is_none())
}
#[test]
fn ship() {
    let f = Fixture::new(
        r#"
        if [ "$1" = auth ]; then exit 0; fi
        echo '{"headRefName":"main","number":7,"state":"OPEN","url":"https://github.com/team/project/pull/7"}'
    "#,
    );
    let result = f.repo.ship_info(&f.cli("main"));
    assert_eq!(result["ghReady"], true);
    assert_eq!(result["pr"]["number"], 7)
}
#[test]
fn graphql() {
    let f = Fixture::new(
        r#"
        if [ "$1" = auth ]; then exit 0; fi
        [ "$#" -eq 6 ]
        [ "$1 $2 $3 $4 $5" = "api graphql --hostname github.com -f" ]
        case "$6" in 'query=query '*pullRequests*) ;; *) exit 1;; esac
        echo '{"data":{"repository":{"b0":{"nodes":[{"headRefName":"topic","number":7,"state":"OPEN","url":"https://github.com/team/project/pull/7","isCrossRepository":false}]}}}}'
    "#,
    );
    let r = f.repo.pulls(&f.cli("topic"), &["topic".into()], &[]);
    assert_eq!(r["prs"][0]["branch"], "topic")
}
#[test]
fn graphql_failure() {
    let f = Fixture::new(r#"if [ "$1" = auth ]; then exit 0; fi; exit 2"#);
    let r = f.repo.pulls(&f.cli("topic"), &[], &[7]);
    assert_eq!(r["ghReady"], true);
    assert_eq!(r["prs"].as_array().unwrap().len(), 0)
}
#[test]
fn api_args() {
    let f = Fixture::new(
        r#"
        [ "$*" = "api --hostname github.com --include repos/team/project/pulls/7" ]
        printf 'HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n{"title":"ok"}'
    "#,
    );
    let response = f.cli("main").fetch(&id());
    assert_eq!(response.status, 200);
    assert_eq!(response.data["title"], "ok")
}
#[test]
fn api_not_found() {
    let f = Fixture::new(r#"printf 'HTTP/2 404 Not Found\n\nerror';exit 1"#);
    let cli = f.cli("main");
    let budget = Budget::new(true);
    assert_eq!(Previews::new("dev", &cli, &budget).get(&id()), Err(404))
}
#[test]
fn api_limited() {
    let f = Fixture::new(r#"printf 'HTTP/2 403 Forbidden\nRetry-After: 91\n\nerror';exit 1"#);
    let r = f.cli("main").fetch(&id());
    assert!(r.limited());
    assert_eq!(r.cooldown(1.).unwrap().as_secs(), 91)
}
#[test]
fn api_no_headers() {
    let f = Fixture::new("echo bad");
    assert_eq!(f.cli("main").fetch(&id()).status, 0)
}
#[test]
fn api_invalid_json() {
    let f = Fixture::new(r#"printf 'HTTP/2 200 OK\n\nbad'"#);
    assert_eq!(f.cli("main").fetch(&id()).status, 0)
}
#[test]
fn invalid_cli() {
    let f = Fixture::new("exit 0");
    assert!(matches!(
        GithubCli::new("gh", &f.repo, "main", &f.home, None),
        Err(400)
    ))
}
#[test]
fn invalid_home() {
    let f = Fixture::new("exit 0");
    for home in ["/", "relative"] {
        assert!(matches!(
            GithubCli::new(f.program(), &f.repo, "main", Path::new(home), None),
            Err(400)
        ))
    }
}
#[test]
fn invalid_branch() {
    let f = Fixture::new("exit 0");
    for branch in ["-x", "a\nb", &"x".repeat(1025)] {
        assert!(matches!(
            GithubCli::new(f.program(), &f.repo, branch, &f.home, None),
            Err(400)
        ))
    }
}
#[test]
fn invalid_token() {
    let f = Fixture::new("exit 0");
    for token in ["", "a\0b", "x\ny"] {
        assert!(matches!(
            GithubCli::new(f.program(), &f.repo, "main", &f.home, Some(token)),
            Err(400)
        ))
    }
}
