use amateras_agent::{
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        projects_db,
        web_deps::Host,
        web_routers::{
            chat_workspaces::{resolve_chat_cwd, ChatWorkspaces},
            files::WorkspaceFiles,
        },
        web_server_app::{App, Request},
    },
    persistence::sqlite::conversation::_store::sql_common,
    tui_gateway::methods_projects::DiscoveryPolicy,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const CHAT: &str = "/api/chat/workspaces";
const DEFAULT: &str = "/api/fs/default-cwd";
struct Sandbox {
    home: PathBuf,
    cwd: PathBuf,
    projects: Connection,
}
impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&tmp).unwrap();
        let home = tmp.join(format!(
            "picker-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home).unwrap();
        let home = home.canonicalize().unwrap();
        let cwd = home.join("work");
        fs::create_dir(&cwd).unwrap();
        let mut projects = Connection::open_in_memory().unwrap();
        projects_db::init_db(&mut projects).unwrap();
        Self {
            home,
            cwd,
            projects,
        }
    }
    fn dir(&self, name: &str) -> PathBuf {
        let path = self.cwd.join(name);
        fs::create_dir_all(&path).unwrap();
        path
    }
    fn file(&self, name: &str, data: &str) -> PathBuf {
        let path = self.cwd.join(name);
        fs::write(&path, data).unwrap();
        path
    }
    fn repo(&self, name: &str) -> PathBuf {
        let path = self.dir(name);
        fs::create_dir(path.join(".git")).unwrap();
        path
    }
    fn policy(&self, config: Value) -> DiscoveryPolicy {
        DiscoveryPolicy::new(&self.home, &self.cwd.join("state"), &config).unwrap()
    }
    fn picker<'a>(
        &'a self,
        policy: &'a DiscoveryPolicy,
        sessions: Option<&'a Connection>,
    ) -> ChatWorkspaces<'a> {
        ChatWorkspaces {
            profile: "default",
            projects: &self.projects,
            sessions,
            policy,
            default_cwd: &self.cwd,
        }
    }
    fn list(&self, config: Value, query: &str) -> Value {
        get(
            &self.picker(&self.policy(config), None),
            &format!("{CHAT}{query}"),
        )
    }
    fn files(&self) -> WorkspaceFiles {
        WorkspaceFiles::new("default", &self.home, &self.cwd, Some("feat/start")).unwrap()
    }
    fn cache(&mut self, name: &str, label: &str) {
        projects_db::record_discovered_repos(
            &mut self.projects,
            &[(
                self.cwd.join(name).to_str().unwrap().into(),
                Some(label.into()),
            )],
            false,
            None,
            false,
        )
        .unwrap();
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.home).unwrap()
    }
}
fn user(profile: Option<&str>) -> Principal {
    Principal {
        user: "alice".into(),
        provider: "local".into(),
        profile: profile.map(str::to_owned),
        source: Source::Session,
        local_owner: false,
    }
}
fn request(h: &dyn Host, target: &str, p: Option<&Principal>) -> Result<Value, u16> {
    let origin = "https://app.example";
    let req = Request {
        method: "GET",
        target,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: None,
        principal: p,
    };
    App::new(origin, "", 65536, "webapp")
        .unwrap()
        .dispatch(req, &[][..], h)
}
fn read(h: &dyn Host, target: &str) -> Result<Value, u16> {
    request(h, target, Some(&user(None)))
}
fn get(h: &dyn Host, target: &str) -> Value {
    read(h, target).unwrap_or_else(|status| panic!("{target}: {status}"))
}
fn labels(result: &Value) -> Vec<&str> {
    result["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["label"].as_str().unwrap())
        .collect()
}
fn state() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE sessions(id TEXT PRIMARY KEY,revision INTEGER DEFAULT 1,updated_at INTEGER,
        row_count INTEGER DEFAULT 1,archived INTEGER DEFAULT 0,pinned INTEGER DEFAULT 0);
        CREATE TABLE messages(session_id TEXT,body TEXT);",
    )
    .unwrap();
    sql_common::ensure_store_schema(&db).unwrap();
    db
}
fn record(db: &Connection, id: &str, path: &Path, time: i64) {
    db.execute("INSERT INTO sessions(id,started_at,source,title,cwd,git_repo_root) VALUES(?1,?2,'cli','private',?3,?3)",params![id,time,path.to_str()]).unwrap();
}
mod picker {
    use super::*;
    #[test]
    fn uninitialized() {
        let s = Sandbox::new();
        let data = s.list(json!({}), "");
        assert_eq!(
            data,
            json!({"home":s.home,"default_cwd":s.cwd,"scan_enabled":true,"projects":[],"repos":[]})
        );
        assert_eq!(fs::read_dir(&s.home).unwrap().count(), 1)
    }
    #[test]
    fn visible_project() {
        let mut s = Sandbox::new();
        let key = projects_db::create_project(
            &mut s.projects,
            &json!({"name":"Visible","primary_path":s.cwd}),
        )
        .unwrap();
        let r = s.list(json!({}), "");
        let p = &r["projects"][0];
        assert_eq!(p["id"], key);
        assert_eq!(p["name"], "Visible");
        assert_eq!(p["primary_path"], json!(s.cwd))
    }
    #[test]
    fn archived_project() {
        let mut s = Sandbox::new();
        projects_db::create_project(&mut s.projects, &json!({"name":"Old"})).unwrap();
        s.projects
            .execute("UPDATE projects SET archived=1", [])
            .unwrap();
        assert_eq!(s.list(json!({}), "")["projects"], json!([]))
    }
    #[test]
    fn other_owner() {
        let mut s = Sandbox::new();
        projects_db::create_project(&mut s.projects, &json!({"name":"Other"})).unwrap();
        s.projects
            .execute("UPDATE project_agents SET profile='other'", [])
            .unwrap();
        assert_eq!(s.list(json!({}), "")["projects"], json!([]))
    }
    #[test]
    fn no_implicit_scan() {
        let s = Sandbox::new();
        s.repo("repo");
        assert_eq!(s.list(json!({"roots":["work"]}), "")["repos"], json!([]))
    }
    #[test]
    fn false_scan() {
        let s = Sandbox::new();
        s.repo("repo");
        assert_eq!(
            s.list(json!({"roots":["work"]}), "?scan=0")["repos"],
            json!([])
        )
    }
    #[test]
    fn disabled() {
        let s = Sandbox::new();
        s.repo("repo");
        let r = s.list(json!({"roots":["work"],"enabled":false}), "?scan=true");
        assert_eq!(r["repos"], json!([]));
        assert_eq!(r["scan_enabled"], false)
    }
    #[test]
    fn configured_roots() {
        let s = Sandbox::new();
        s.repo("one");
        s.repo("two");
        let r = s.list(json!({"repo_scan_roots":["~/work/two"]}), "?scan=1");
        assert_eq!(labels(&r), ["two"])
    }
    #[test]
    fn no_roots() {
        let s = Sandbox::new();
        s.repo("one");
        assert_eq!(s.list(json!({}), "?scan=1")["repos"], json!([]))
    }
    #[test]
    fn repo_shape() {
        let s = Sandbox::new();
        let repo = s.repo("one");
        let r = s.list(json!({"roots":["work"]}), "?scan=true");
        assert_eq!(
            r["repos"],
            json!([{"label":"one","root":repo,"sessions":0,"last_active":0.0}])
        )
    }
    #[test]
    fn nested_repos() {
        let s = Sandbox::new();
        s.repo("parent");
        s.repo("parent/child");
        assert_eq!(
            labels(&s.list(json!({"roots":["work"]}), "?scan=1")),
            ["parent"]
        )
    }
    #[test]
    fn state_tree() {
        let s = Sandbox::new();
        s.repo("state/db");
        s.repo("state2");
        assert_eq!(
            labels(&s.list(json!({"roots":["work"]}), "?scan=1")),
            ["state2"]
        )
    }
    #[test]
    fn hidden_and_generated() {
        let s = Sandbox::new();
        s.repo(".tmp/tmp");
        s.repo("node_modules/something");
        s.repo("unrelated");
        assert_eq!(
            labels(&s.list(json!({"roots":["work"]}), "?scan=1")),
            ["unrelated"]
        )
    }
    #[test]
    fn exclude_paths() {
        let s = Sandbox::new();
        s.repo("skip/one");
        s.repo("skip-other");
        assert_eq!(
            labels(&s.list(
                json!({"roots":["work"],"exclude_paths":["work/skip"]}),
                "?scan=1"
            )),
            ["skip-other"]
        )
    }
    #[test]
    fn sorting() {
        let s = Sandbox::new();
        s.repo("z");
        s.repo("a");
        s.repo("n");
        assert_eq!(
            labels(&s.list(json!({"roots":["work"]}), "?scan=1")),
            ["a", "n", "z"]
        )
    }
    #[test]
    fn duplicates() {
        let s = Sandbox::new();
        s.repo("repos/a");
        assert_eq!(
            labels(&s.list(
                json!({"roots":["work","work/repos","work/repos/a"]}),
                "?scan=1"
            )),
            ["a"]
        )
    }
    #[test]
    fn missing_root() {
        let s = Sandbox::new();
        s.repo("ok");
        assert_eq!(
            labels(&s.list(json!({"roots":["work","offline"]}), "?scan=1")),
            ["ok"]
        )
    }
    #[test]
    fn no_persistence() {
        let s = Sandbox::new();
        s.repo("one");
        s.projects.execute_batch("PRAGMA query_only=ON").unwrap();
        let config = json!({"roots":["work"]});
        assert_eq!(labels(&s.list(config.clone(), "?scan=1")), ["one"]);
        assert!(labels(&s.list(config, "")).is_empty());
        assert!(projects_db::get_discovery_policy_key(&s.projects)
            .unwrap()
            .is_none())
    }
    #[test]
    fn cache_label() {
        let mut s = Sandbox::new();
        s.cache("workdir", "Custom");
        let r = s.list(json!({}), "");
        assert_eq!(labels(&r), ["Custom"]);
        assert_eq!(r["repos"][0]["sessions"], 0)
    }
    #[test]
    fn disabled_hides_cache() {
        let mut s = Sandbox::new();
        s.cache("workdir", "Custom");
        assert!(labels(&s.list(json!({"enabled":false}), "?scan=1")).is_empty());
        assert_eq!(
            projects_db::list_discovered_repos(&s.projects)
                .unwrap()
                .len(),
            1
        )
    }
    #[test]
    fn stale_policy() {
        let mut s = Sandbox::new();
        s.cache("one", "Cached");
        assert!(labels(&s.list(json!({"roots":["work"]}), "")).is_empty());
        assert_eq!(labels(&s.list(json!({}), "")), ["Cached"])
    }
    #[test]
    fn incomplete_refresh() {
        let mut s = Sandbox::new();
        s.repo("one");
        let key = json!({"enabled":true,"exclude_paths":[],"roots":[s.home.join("offline"),s.cwd]})
            .to_string();
        projects_db::record_discovered_repos(
            &mut s.projects,
            &[(
                s.cwd.join("two").to_str().unwrap().into(),
                Some("Cached".into()),
            )],
            true,
            Some(&key),
            false,
        )
        .unwrap();
        let r = s.list(json!({"roots":["work","offline"]}), "?scan=1");
        assert_eq!(labels(&r), ["one", "Cached"])
    }
    #[test]
    fn complete_refresh() {
        let mut s = Sandbox::new();
        s.repo("one");
        let key = json!({"enabled":true,"exclude_paths":[],"roots":[s.cwd]}).to_string();
        projects_db::record_discovered_repos(
            &mut s.projects,
            &[(
                s.cwd.join("two").to_str().unwrap().into(),
                Some("Cached".into()),
            )],
            true,
            Some(&key),
            false,
        )
        .unwrap();
        let r = s.list(json!({"roots":["work"]}), "?scan=1");
        assert_eq!(labels(&r), ["one"]);
        assert_eq!(
            projects_db::list_discovered_repos(&s.projects)
                .unwrap()
                .len(),
            1
        )
    }
    #[cfg(unix)]
    #[test]
    fn no_link_walk() {
        let s = Sandbox::new();
        s.repo("outside");
        let inner = s.dir("inside");
        std::os::unix::fs::symlink(s.cwd.join("outside"), inner.join("shortcut")).unwrap();
        assert!(labels(&s.list(json!({"roots":["work/inside"]}), "?scan=1")).is_empty())
    }
    #[test]
    fn malformed_bool() {
        let s = Sandbox::new();
        let p = s.policy(json!({}));
        assert_eq!(
            read(&s.picker(&p, None), &format!("{CHAT}?scan=maybe")),
            Err(422)
        )
    }
    #[test]
    fn invalid_default() {
        let s = Sandbox::new();
        let p = s.policy(json!({}));
        let mut h = s.picker(&p, None);
        h.default_cwd = Path::new("relative");
        assert_eq!(read(&h, CHAT), Err(503))
    }
    #[test]
    fn mismatched_context() {
        let s = Sandbox::new();
        let p = s.policy(json!({}));
        let mut h = s.picker(&p, None);
        h.profile = "other";
        assert_eq!(read(&h, CHAT), Err(403))
    }
    #[test]
    fn non_default_context() {
        let s = Sandbox::new();
        s.projects
            .execute("UPDATE temp.project_context SET profile='alice'", [])
            .unwrap();
        let p = s.policy(json!({}));
        let mut h = s.picker(&p, None);
        h.profile = "alice";
        assert_eq!(
            get(&h, &format!("{CHAT}?profile=alice"))["home"],
            json!(s.home)
        )
    }
}

mod history {
    use super::*;
    fn load(s: &Sandbox, db: &Connection, config: Value) -> Value {
        let policy = s.policy(config);
        get(&s.picker(&policy, Some(db)), CHAT)
    }
    #[test]
    fn derived() {
        let s = Sandbox::new();
        let db = state();
        let path = s.cwd.join("app");
        record(&db, "a", &path, 123);
        let result = load(&s, &db, json!({}));
        assert_eq!(
            result["repos"],
            json!([{"label":"app","root":path,"sessions":1,"last_active":123.0}])
        );
        assert!(!result.to_string().contains("private"))
    }
    #[test]
    fn ordered() {
        let s = Sandbox::new();
        let db = state();
        record(&db, "a", &s.cwd.join("app"), 100);
        record(&db, "z", &s.cwd.join("z"), 300);
        assert_eq!(labels(&load(&s, &db, json!({}))), ["z", "app"])
    }
    #[test]
    fn aggregate() {
        let s = Sandbox::new();
        let db = state();
        for (id, t) in [("a", 100), ("b", 220), ("c", 150)] {
            record(&db, id, &s.cwd, t)
        }
        let r = load(&s, &db, json!({}));
        assert_eq!(r["repos"][0]["sessions"], 3);
        assert_eq!(r["repos"][0]["last_active"], 220.0)
    }
    #[test]
    fn cache_and_history() {
        let mut s = Sandbox::new();
        s.cache("app", "Named");
        let db = state();
        record(&db, "a", &s.cwd.join("app"), 101);
        let r = load(&s, &db, json!({}));
        assert_eq!(labels(&r), ["Named"]);
        assert_eq!(r["repos"][0]["sessions"], 1)
    }
    #[test]
    fn history_first() {
        let mut s = Sandbox::new();
        s.cache("cached", "Cached");
        let db = state();
        record(&db, "a", &s.cwd.join("app"), 101);
        assert_eq!(labels(&load(&s, &db, json!({}))), ["app", "Cached"])
    }
    #[test]
    fn scanned_with_history() {
        let s = Sandbox::new();
        let db = state();
        record(&db, "a", &s.repo("app"), 77);
        s.repo("other");
        let policy = s.policy(json!({"roots":["work"]}));
        let r = get(&s.picker(&policy, Some(&db)), &format!("{CHAT}?scan=1"));
        assert_eq!(labels(&r), ["app", "other"]);
        assert_eq!(r["repos"][0]["sessions"], 1)
    }
    #[test]
    fn disabled_keeps_history() {
        let mut s = Sandbox::new();
        s.cache("cached", "Cached");
        let db = state();
        record(&db, "a", &s.cwd.join("app"), 10);
        let r = load(&s, &db, json!({"enabled":false}));
        assert_eq!(labels(&r), ["app"]);
        assert_eq!(r["scan_enabled"], false)
    }
    #[test]
    fn read_only() {
        let s = Sandbox::new();
        let db = state();
        record(&db, "a", &s.cwd, 1);
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        s.projects.execute_batch("PRAGMA query_only=ON").unwrap();
        assert_eq!(labels(&load(&s, &db, json!({}))), ["work"])
    }
    #[test]
    fn no_probe() {
        let s = Sandbox::new();
        let db = state();
        record(&db, "a", &s.repo("local"), 1);
        db.execute("UPDATE sessions SET git_repo_root=NULL", [])
            .unwrap();
        assert!(labels(&load(&s, &db, json!({}))).is_empty())
    }
    #[test]
    fn invalid_roots() {
        let s = Sandbox::new();
        let db = state();
        for (id, path) in [
            ("root", Path::new("/")),
            ("home", s.home.as_path()),
            ("parent", s.home.parent().unwrap()),
            ("relative", Path::new("work")),
            ("empty", Path::new("")),
        ] {
            record(&db, id, path, 10)
        }
        record(&db, "state", &s.cwd.join("state/private"), 10);
        assert!(labels(&load(&s, &db, json!({}))).is_empty())
    }
    #[test]
    fn profile() {
        let s = Sandbox::new();
        let db = state();
        record(&db, "a", &s.cwd, 1);
        record(&db, "b", &s.cwd.join("private"), 2);
        db.execute_batch("UPDATE sessions SET profile_name='default' WHERE id='a';UPDATE sessions SET profile_name='other' WHERE id='b'").unwrap();
        assert_eq!(labels(&load(&s, &db, json!({}))), ["work"])
    }
    #[test]
    fn visibility() {
        let s = Sandbox::new();
        let db = state();
        for id in ["hidden", "archived", "deleted", "ok"] {
            record(&db, id, &s.cwd.join(id), 10)
        }
        db.execute_batch("UPDATE sessions SET hidden=1 WHERE id='hidden';UPDATE sessions SET archived=1 WHERE id='archived';UPDATE sessions SET archived=2 WHERE id='deleted'").unwrap();
        assert_eq!(labels(&load(&s, &db, json!({}))), ["ok"])
    }
    #[test]
    fn corrupt() {
        let s = Sandbox::new();
        let db = Connection::open_in_memory().unwrap();
        let policy = s.policy(json!({}));
        assert_eq!(read(&s.picker(&policy, Some(&db)), CHAT), Err(503))
    }
}
mod resolution {
    use super::*;
    #[test]
    fn unset() {
        for raw in [None, Some(""), Some(" \t ")] {
            assert_eq!(resolve_chat_cwd(raw, Path::new("relative")), Ok(None))
        }
    }
    #[test]
    fn absolute() {
        let s = Sandbox::new();
        let dir = s.dir("workspace");
        assert_eq!(
            resolve_chat_cwd(dir.to_str(), &s.home),
            Ok(Some(dir.clone()))
        )
    }
    #[test]
    fn home() {
        let s = Sandbox::new();
        assert_eq!(
            resolve_chat_cwd(Some("~"), &s.home),
            Ok(Some(s.home.clone()))
        )
    }
    #[test]
    fn home_subdir() {
        let s = Sandbox::new();
        assert_eq!(
            resolve_chat_cwd(Some("~/work"), &s.home),
            Ok(Some(s.cwd.clone()))
        )
    }
    #[test]
    fn trimmed() {
        let s = Sandbox::new();
        assert_eq!(
            resolve_chat_cwd(Some("  ~/work \n"), &s.home),
            Ok(Some(s.cwd.clone()))
        )
    }
    #[test]
    fn repeated_slash() {
        let s = Sandbox::new();
        assert_eq!(
            resolve_chat_cwd(Some("~//work//"), &s.home),
            Ok(Some(s.cwd.clone()))
        )
    }
    #[test]
    fn unicode_and_spaces() {
        let s = Sandbox::new();
        let dir = s.dir("開発 1");
        assert_eq!(
            resolve_chat_cwd(Some("~/work/開発 1"), &s.home),
            Ok(Some(dir.canonicalize().unwrap()))
        )
    }
    #[test]
    fn current_component() {
        let s = Sandbox::new();
        assert_eq!(
            resolve_chat_cwd(Some("~/./work/."), &s.home),
            Ok(Some(s.cwd.clone()))
        )
    }
    #[test]
    fn dotdot() {
        let s = Sandbox::new();
        s.dir("nested");
        assert_eq!(
            resolve_chat_cwd(Some("~/work/nested/.."), &s.home),
            Ok(Some(s.cwd.clone()))
        )
    }
    #[test]
    fn file() {
        let s = Sandbox::new();
        s.file("readme", "");
        assert_eq!(resolve_chat_cwd(Some("~/work/readme"), &s.home), Err(400))
    }
    #[test]
    fn missing() {
        let s = Sandbox::new();
        assert_eq!(resolve_chat_cwd(Some("~/missing"), &s.home), Err(400));
        assert!(!s.home.join("missing").exists())
    }
    #[test]
    fn invalid_home() {
        assert_eq!(
            resolve_chat_cwd(Some("~/work"), Path::new("relative")),
            Err(400)
        )
    }
    #[test]
    fn relative() {
        let s = Sandbox::new();
        for raw in [
            "work",
            ".",
            "..",
            "~/a\0x",
            "~user/work",
            "./work",
            "~other",
            "~/a\nb",
        ] {
            assert_eq!(resolve_chat_cwd(Some(raw), &s.home), Err(400))
        }
    }
    #[test]
    fn forbidden_namespaces() {
        let s = Sandbox::new();
        for raw in [
            "/dev",
            "/proc",
            "/sys",
            "//server/share",
            r"\\server\share",
            r"\\?\C:\work",
        ] {
            assert_eq!(resolve_chat_cwd(Some(raw), &s.home), Err(400))
        }
    }
    #[test]
    fn length() {
        let s = Sandbox::new();
        assert_eq!(
            resolve_chat_cwd(Some(&format!("~/{}", "x".repeat(4096))), &s.home),
            Err(400)
        )
    }
    #[cfg(unix)]
    #[test]
    fn symlink_target() {
        let s = Sandbox::new();
        let dir = s.dir("real");
        std::os::unix::fs::symlink(&dir, s.cwd.join("link")).unwrap();
        assert_eq!(
            resolve_chat_cwd(Some("~/work/link"), &s.home),
            Ok(Some(dir))
        )
    }
    #[cfg(unix)]
    #[test]
    fn symlink_cycle() {
        let s = Sandbox::new();
        std::os::unix::fs::symlink("cycle", s.cwd.join("cycle")).unwrap();
        assert_eq!(resolve_chat_cwd(Some("~/work/cycle"), &s.home), Err(400))
    }
}
mod auth {
    use super::*;
    fn check(p: Option<&Principal>, query: &str, expected: Result<(), u16>) {
        let s = Sandbox::new();
        let policy = s.policy(json!({}));
        let picker = s.picker(&policy, None);
        let files = s.files();
        for (h, target) in [(&picker as &dyn Host, CHAT), (&files as &dyn Host, DEFAULT)] {
            assert_eq!(
                request(h, &format!("{target}{query}"), p).map(|_| ()),
                expected
            )
        }
    }
    #[test]
    fn anonymous() {
        check(None, "", Err(401))
    }
    #[test]
    fn matching() {
        check(Some(&user(Some("default"))), "?profile=default", Ok(()))
    }
    #[test]
    fn implicit() {
        check(Some(&user(Some("default"))), "", Ok(()))
    }
    #[test]
    fn mismatch() {
        check(Some(&user(Some("work"))), "", Err(403))
    }
    #[test]
    fn forged() {
        check(Some(&user(Some("work"))), "?profile=default", Err(403))
    }
    #[test]
    fn unavailable() {
        check(Some(&user(None)), "?profile=other", Err(403))
    }
    #[test]
    fn all() {
        check(Some(&user(None)), "?profile=all", Err(403))
    }
    #[test]
    fn wrong_routes() {
        let s = Sandbox::new();
        let p = s.policy(json!({}));
        assert!(read(&s.files(), CHAT).is_err());
        assert!(read(&s.picker(&p, None), DEFAULT).is_err())
    }
    #[test]
    fn untrusted() {
        let s = Sandbox::new();
        let p = s.policy(json!({}));
        let mut u = user(None);
        for source in [
            Source::SocketTicket,
            Source::RoomGrant,
            Source::Activation,
            Source::Peer,
            Source::Webhook,
        ] {
            u.source = source;
            assert!(request(&s.files(), DEFAULT, Some(&u)).is_err());
            assert!(request(&s.picker(&p, None), CHAT, Some(&u)).is_err())
        }
    }
    #[test]
    fn invalid_user() {
        let s = Sandbox::new();
        let mut u = user(None);
        u.user.clear();
        assert!(request(&s.files(), DEFAULT, Some(&u)).is_err())
    }
}
