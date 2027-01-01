use amateras_agent::hermes_cli::{
    dashboard_auth::base::{Principal, Source},
    web_git::{Changes, Comparison, Inventory, Review, Side},
    web_routers::git::{GitDashboard, GitReview},
    web_server_app::{App, Request},
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

const ROOT: &str = "/home/user/app";
const LIST: &str = "review/list";
const DIFF: &str = "review/diff";
const FILE: &str = "file-diff";
const CTX: &str = "review/commit-context";
const REV: &str = "review/rev-parse";
fn user() -> Principal {
    Principal {
        profile: Some("default".into()),
        provider: "local".into(),
        user: "me".into(),
        source: Source::Session,
        local_owner: false,
    }
}
fn call(route: &str, p: Option<&Principal>, root: &str) -> Result<Value, u16> {
    let mut review = Review::default();
    review.set_revision("HEAD", &"a".repeat(40));
    review.set_revision("refs/heads/dev", &"b".repeat(40));
    review.set_recent("summary");
    let mut branch = Comparison::new("3\t2\tfile\n4\t5\t.env");
    branch.patch("file", "branch".into());
    branch.patch(".env", "secret".into());
    review.set_branch("trunk", branch);
    let mut turn = Comparison::new("2\t2\tfile");
    turn.patch("file", "turn".into());
    review.set_turn("prev", turn);
    review.patch(Side::Index, "file", "staged".into());
    review.patch(Side::Working, "file", "unstaged".into());
    review.patch(Side::Head, "file", "full".into());
    review.patch(Side::New, "new", "all".into());
    for name in [
        ".env",
        "auth.json",
        "../escape",
        "src/.ssh/config",
        "target/build",
        ".git/config",
        "note\ntext",
        "bad\\path",
        "dir/.aws/config",
    ] {
        review.patch(Side::Head, name, "secret".into());
        review.patch(Side::Working, name, "secret".into());
    }
    for name in ["a[1]", "src/f", "a b", "-name", "x%2fy", "文"] {
        review.patch(Side::Working, name, format!("matched {name}"));
    }
    let c = Changes::parse(
        "1 .M N... a b c d e file\0? new\0? .env\0? ../escape\0? auth.json\0",
        "",
        "",
        "",
        &BTreeMap::from([("new".into(), 2)]),
        None,
    );
    let inventory = Inventory::parse("main", "", "", "", "", "");
    let dashboard = GitDashboard {
        profile: "default",
        home: Path::new("/home/user"),
        root: Path::new(root),
        inventory: &inventory,
        changes: Some(&c),
    };
    let host = GitReview {
        dashboard,
        review: &review,
    };
    let target = format!("/api/git/{route}");
    let origin = "https://app.example";
    let req = Request {
        method: "GET",
        target: &target,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: None,
        principal: p,
    };
    App::new(origin, "", 32768, "webapp")
        .unwrap()
        .dispatch(req, &[][..], &host)
}
fn read(op: &str, query: &str) -> Result<Value, u16> {
    call(&format!("{op}?path=~/app{query}"), Some(&user()), ROOT)
}
fn get(op: &str, query: &str) -> Value {
    read(op, query).unwrap_or_else(|status| panic!("{op}{query} gave {status}"))
}
mod diff {
    use super::*;
    #[test]
    fn default() {
        assert_eq!(get(DIFF, "&file=file"), json!({"diff":"unstaged"}))
    }
    #[test]
    fn staged() {
        assert_eq!(get(DIFF, "&file=file&staged=1"), json!({"diff":"staged"}))
    }
    #[test]
    fn false_staged() {
        assert_eq!(get(DIFF, "&file=file&staged=false")["diff"], "unstaged")
    }
    #[test]
    fn bad_staged() {
        assert_eq!(read(DIFF, "&file=file&staged=bogus"), Err(422))
    }
    #[test]
    fn branch() {
        assert_eq!(
            get(DIFF, "&file=file&scope=branch&staged=true")["diff"],
            "branch"
        )
    }
    #[test]
    fn last_turn() {
        assert_eq!(
            get(DIFF, "&file=file&scope=lastTurn&base=prev")["diff"],
            "turn"
        )
    }
    #[test]
    fn missing_base() {
        assert_eq!(get(DIFF, "&file=file&scope=lastTurn")["diff"], "")
    }
    #[test]
    fn stale_base() {
        assert_eq!(get(DIFF, "&file=file&scope=lastTurn&base=old")["diff"], "")
    }
    #[test]
    fn invalid_scope() {
        assert_eq!(read(DIFF, "&file=file&scope=other"), Err(400))
    }
    #[test]
    fn leading_dash() {
        assert_eq!(read(DIFF, "&file=file&scope=lastTurn&base=--all"), Err(400))
    }
    #[test]
    fn head() {
        assert_eq!(get(FILE, "&file=file"), json!({"diff":"full"}))
    }
    #[test]
    fn new_file() {
        assert_eq!(get(FILE, "&file=new")["diff"], "all")
    }
    #[test]
    fn new_unstaged() {
        assert_eq!(get(DIFF, "&file=new")["diff"], "all")
    }
    #[test]
    fn new_index() {
        assert_eq!(get(DIFF, "&file=new&staged=1")["diff"], "")
    }
    #[test]
    fn clean() {
        assert_eq!(get(FILE, "&file=missing")["diff"], "")
    }
    #[test]
    fn no_file() {
        assert_eq!(read(FILE, ""), Err(422))
    }
    #[test]
    fn root_absolute() {
        assert_eq!(get(FILE, "&file=/home/user/app/file")["diff"], "full")
    }
    #[test]
    fn nested_absolute() {
        assert_eq!(
            get(DIFF, "&file=/home/user/app/src/f")["diff"],
            "matched src/f"
        )
    }
    #[test]
    fn nested() {
        assert_eq!(get(DIFF, "&file=src%2Ff")["diff"], "matched src/f")
    }
    #[test]
    fn literal_square() {
        assert_eq!(get(DIFF, "&file=a%5B1%5D")["diff"], "matched a[1]");
        assert_eq!(get(DIFF, "&file=a1")["diff"], "")
    }
    #[test]
    fn space() {
        assert_eq!(get(DIFF, "&file=a%20b")["diff"], "matched a b")
    }
    #[test]
    fn dash() {
        assert_eq!(get(DIFF, "&file=-name")["diff"], "matched -name")
    }
    #[test]
    fn unicode() {
        assert_eq!(get(DIFF, "&file=%E6%96%87")["diff"], "matched 文")
    }
    #[test]
    fn no_second_decode() {
        assert_eq!(get(DIFF, "&file=x%252fy")["diff"], "matched x%2fy")
    }
    #[test]
    fn not_a_glob() {
        assert_eq!(get(DIFF, "&file=*")["diff"], "")
    }
}
mod metadata {
    use super::*;
    #[test]
    fn default_listing() {
        let r = get(LIST, "");
        let rows = r["files"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["path"], "file");
        assert_eq!(rows[1]["path"], "new")
    }
    #[test]
    fn branch_listing() {
        assert_eq!(
            get(LIST, "&scope=branch"),
            json!({"base":"trunk","files":[{"path":"file","added":3,"removed":2,"staged":false,"status":"M"}]})
        )
    }
    #[test]
    fn turn_listing() {
        let r = get(LIST, "&scope=lastTurn&base=prev");
        assert_eq!(r["base"], "prev");
        assert_eq!(r["files"][1]["added"], 2)
    }
    #[test]
    fn turn_without_base() {
        assert_eq!(
            get(LIST, "&scope=lastTurn"),
            json!({"base":null,"files":[]})
        )
    }
    #[test]
    fn invalid_turn() {
        assert_eq!(read(LIST, "&scope=lastTurn&base=-foo"), Err(400))
    }
    #[test]
    fn context() {
        assert_eq!(
            get(CTX, ""),
            json!({"diff":"full\n# New (untracked) files:\n#   new\n","recent":"summary"})
        )
    }
    #[test]
    fn default_ref() {
        assert_eq!(get(REV, ""), json!({"sha":"a".repeat(40)}))
    }
    #[test]
    fn branch_ref() {
        assert_eq!(
            get(REV, "&ref=refs/heads/dev"),
            json!({"sha":"b".repeat(40)})
        )
    }
    #[test]
    fn unknown_ref() {
        assert_eq!(get(REV, "&ref=missing"), json!({"sha":null}))
    }
    #[test]
    fn switch_ref() {
        assert_eq!(read(REV, "&ref=--help"), Err(400))
    }
    #[test]
    fn previous_routes() {
        assert_eq!(get("branches", "")["branches"][0]["name"], "main");
        assert_eq!(get("worktrees", ""), json!({"worktrees":[]}));
        assert_eq!(get("status", "")["changed"], 5)
    }
}
mod guards {
    use super::*;
    macro_rules! denied{
    ($($case:ident => $file:literal),+$(,)?)=>{
        $(
            #[test]
            fn $case(){
                for route in [FILE,DIFF]{
                    assert_eq!(read(route,concat!("&file=",$file)),Err(403));
                }
            }
        )+
    }
}
    denied! {
        outside=>"/home/user/other/file",
        sibling=>"/home/user/app2/file",
        parent=>"../escape",
        nested_parent=>"src/../file",
        encoded_parent=>"%2e%2e%2fescape",
        dot=>".",
        dot_component=>"src/./f",
        repeated=>"src//f",
        trailing=>"src/",
        credentials=>"auth.json",
        env=>".env",
        upper=>"src/.ENV.PROD",
        ssh=>"src/.ssh/config",
        aws=>"dir/.aws/config",
        git=>".git/config",
        build=>"target/build",
        windows=>"bad%5Cpath",
        spec=>"%3A%28glob%29file",
        absolute_hidden=>"/home/user/app/.env",
        metadata=>"state.db",
    }
    #[test]
    fn anonymous() {
        assert_eq!(call("review/list?path=~/app", None, ROOT), Err(401))
    }
    #[test]
    fn peer() {
        let mut p = user();
        p.source = Source::Peer;
        assert!(call("review/commit-context?path=~/app", Some(&p), ROOT).is_err())
    }
    #[test]
    fn profile() {
        let mut p = user();
        p.profile = Some("work".into());
        assert_eq!(
            call("review/commit-context?path=~/app", Some(&p), ROOT),
            Err(403)
        )
    }
    #[test]
    fn wrong_repository() {
        for op in [LIST, CTX, REV] {
            assert_eq!(
                call(&format!("{op}?path=~/other"), Some(&user()), ROOT),
                Err(403)
            )
        }
    }
    #[test]
    fn top_level() {
        assert_eq!(
            call("review/commit-context?path=/", Some(&user()), "/"),
            Err(403)
        )
    }
    #[test]
    fn no_relative_root() {
        assert_eq!(
            call("review/commit-context?path=~/app", Some(&user()), "app"),
            Err(403)
        )
    }
    #[test]
    fn unrelated() {
        assert!(read("gh-auth", "").is_err())
    }
}
