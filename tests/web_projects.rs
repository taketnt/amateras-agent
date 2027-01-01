use amateras_agent::{
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_routers::profiles::{ProfileProjects, ProfileSessions, ProfileStore},
        web_server_app::{App, Request},
    },
    persistence::sqlite::conversation::_store::sql_common,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn create() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,revision INTEGER DEFAULT 1,updated_at INTEGER,
        row_count INTEGER DEFAULT 1,archived INTEGER DEFAULT 0,pinned INTEGER DEFAULT 0,
        input_tokens INTEGER DEFAULT 2,output_tokens INTEGER DEFAULT 3,actual_cost_usd REAL,estimated_cost_usd REAL DEFAULT 0.25,project_id TEXT);
        CREATE TABLE messages(session_id TEXT,body TEXT);").unwrap();
    sql_common::ensure_store_schema(&db).unwrap();
    db
}
fn add(db: &Connection, id: &str, t: i64, source: &str) {
    db.execute(
        "INSERT INTO sessions(id,started_at,source,title,system_prompt) VALUES(?,?,?,?,'secret')",
        params![id, t, source, id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO messages VALUES(?,?)",
        params![
            id,
            json!({"role":"user","content":format!("prompt {id}")}).to_string()
        ],
    )
    .unwrap();
}
fn principal(profile: Option<&str>) -> Principal {
    Principal {
        user: "alice".into(),
        provider: "local".into(),
        profile: profile.map(str::to_owned),
        source: Source::Session,
        local_owner: false,
    }
}

const TREE: &str = "/api/profiles/projects/tree";
const LINKS: &str = "/api/profiles/sessions/pull-requests";
fn host<'a>(a: &'a Connection, b: &'a Connection) -> ProfileProjects<'a> {
    ProfileProjects {
        sessions: ProfileSessions {
            profiles: BTreeMap::from([
                ("default".into(), ProfileStore::Open(a)),
                ("work".into(), ProfileStore::Open(b)),
            ]),
            now: 800.,
        },
        projects: None,
    }
}
fn call(
    h: &ProfileProjects<'_>,
    target: &str,
    p: Option<&Principal>,
    body: Option<Value>,
) -> Result<Value, u16> {
    let origin = "https://app.example";
    let request = Request {
        method: if body.is_some() { "POST" } else { "GET" },
        target,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: body.as_ref().map(|_| "application/json"),
        principal: p,
    };
    let bytes = body.map(|v| v.to_string()).unwrap_or_default();
    App::new(origin, "", 1 << 20, "webapp")
        .unwrap()
        .dispatch(request, bytes.as_bytes(), h)
}
fn tree(h: &ProfileProjects<'_>, query: &str) -> Value {
    let result = call(h, &format!("{TREE}{query}"), Some(&principal(None)), None).unwrap();
    assert_eq!(result["errors"], json!([]));
    result
}
fn place(db: &Connection, id: &str, t: i64, path: &str) {
    add(db, id, t, "cli");
    db.execute(
        "UPDATE sessions SET git_repo_root=?1,cwd=?1 WHERE id=?2",
        [path, id],
    )
    .unwrap();
}
fn pair() -> (Connection, Connection) {
    let a = create();
    let b = create();
    place(&a, "first", 100, "/code/app");
    place(&a, "third", 300, "/code/app");
    place(&b, "second", 200, "/code/app");
    place(&b, "fourth", 400, "/code/app");
    (a, b)
}
fn shared() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    amateras_agent::hermes_cli::projects_db::init_db(&mut db).unwrap();
    db
}
fn declare(db: &Connection, id: &str, path: &str, profile: &str) {
    db.execute("INSERT INTO projects(id,slug,name,primary_path,color,icon,created_at) VALUES(?1,?1,?1,?2,'red','rocket',1)",[id,path]).unwrap();
    db.execute(
        "INSERT INTO project_folders(project_id,path,is_primary,added_at) VALUES(?,?,1,1)",
        [id, path],
    )
    .unwrap();
    db.execute(
        "INSERT INTO project_agents(project_id,profile,added_at) VALUES(?,?,1)",
        [id, profile],
    )
    .unwrap();
}
fn size(v: &Value) -> usize {
    v.as_array().unwrap().len()
}
mod merged {
    use super::*;
    fn project(query: &str) -> Value {
        let (a, b) = pair();
        let mut r = tree(&host(&a, &b), query);
        assert_eq!(size(&r["projects"]), 1);
        r["projects"][0].take()
    }
    #[test]
    fn no_active_project() {
        let (a, b) = pair();
        let r = tree(&host(&a, &b), "");
        assert_eq!(r.get("active_id"), Some(&Value::Null));
        assert!(r["projects"][0].get("profile").is_none())
    }
    #[test]
    fn auto_identity() {
        let p = project("");
        assert_eq!(p["mergeKey"], "code/app");
        assert_eq!(p["label"], "app");
        assert_eq!(p["isAuto"], true)
    }
    #[test]
    fn count_all() {
        let p = project("?preview_limit=1");
        assert_eq!(p["sessionCount"], 4);
        assert_eq!(p["totalTokens"], 20);
        assert_eq!(p["totalCostUsd"], 1.0)
    }
    #[test]
    fn real_cost_overrides_estimate() {
        let (a, b) = pair();
        b.execute(
            "UPDATE sessions SET actual_cost_usd=1.25 WHERE id='second'",
            [],
        )
        .unwrap();
        assert_eq!(tree(&host(&a, &b), "")["projects"][0]["totalCostUsd"], 2.0)
    }
    #[test]
    fn newest_activity() {
        assert_eq!(project("")["lastActive"].as_f64(), Some(400.))
    }
    #[test]
    fn combined_recent() {
        let p = project("");
        let rows = &p["previewSessions"];
        assert_eq!(size(rows), 3);
        assert_eq!(rows[0]["id"], "fourth");
        assert_eq!(rows[1]["id"], "third");
        assert_eq!(rows[2]["id"], "second")
    }
    #[test]
    fn stamp() {
        let p = project("");
        let rows = &p["previewSessions"];
        assert_eq!(rows[0]["profile"], "work");
        assert_eq!(rows[0]["is_default_profile"], false);
        assert_eq!(rows[1]["profile"], "default");
        assert_eq!(rows[1]["is_default_profile"], true)
    }
    #[test]
    fn prompt_only() {
        let p = project("");
        assert_eq!(p["previewSessions"][0]["preview"], "prompt fourth");
        assert!(!p.to_string().contains("secret"))
    }
    #[test]
    fn first_only() {
        let p = project("?preview_limit=1");
        assert_eq!(size(&p["previewSessions"]), 1);
        assert_eq!(p["previewSessions"][0]["profile"], "work")
    }
    #[test]
    fn no_preview() {
        let p = project("?preview_limit=0");
        assert_eq!(p["previewSessions"], json!([]));
        assert_eq!(p["sessionCount"], 4)
    }
    #[test]
    fn negative_preview() {
        assert_eq!(size(&project("?preview_limit=-3")["previewSessions"]), 0)
    }
    #[test]
    fn extra_preview() {
        assert_eq!(size(&project("?preview_limit=1000")["previewSessions"]), 4)
    }
    #[test]
    fn independent_limits() {
        let p = project("?session_limit=1");
        assert_eq!(p["sessionCount"], 2);
        assert_eq!(p["totalTokens"], 10);
        assert_eq!(p["previewSessions"][1]["id"], "third")
    }
    #[test]
    fn ids_beyond_preview() {
        let (a, b) = pair();
        assert_eq!(
            tree(&host(&a, &b), "?preview_limit=0")["scoped_session_ids"],
            json!(["third", "first", "fourth", "second"])
        )
    }
    #[test]
    fn same_id_two_profiles() {
        let a = create();
        let b = create();
        place(&a, "a", 1, "/code");
        place(&b, "a", 2, "/code");
        let r = tree(&host(&a, &b), "");
        assert_eq!(r["scoped_session_ids"], json!(["a", "a"]));
        assert_eq!(r["projects"][0]["sessionCount"], 2)
    }
    #[test]
    fn compact() {
        let p = project("");
        for k in ["sessionIds", "hasMore", "nextCursor", "shelfSessions"] {
            assert!(p.get(k).is_none())
        }
    }
    #[test]
    fn shared_repo() {
        let p = project("");
        let repos = &p["repos"];
        assert_eq!(size(repos), 1);
        assert_eq!(repos[0]["sessionCount"], 4);
        assert_eq!(repos[0]["path"], "/code/app")
    }
    #[test]
    fn shared_lane() {
        let p = project("");
        let groups = &p["repos"][0]["groups"];
        assert_eq!(size(groups), 1);
        assert_eq!(groups[0]["sessionCount"], 4);
        assert_eq!(groups[0]["sessions"], json!([]))
    }
    #[test]
    fn home() {
        let a = create();
        let b = create();
        add(&a, "a", 10, "cli");
        add(&b, "b", 20, "desktop");
        let r = tree(&host(&a, &b), "");
        assert_eq!(size(&r["projects"]), 1);
        assert_eq!(r["projects"][0]["isNoProject"], true);
        assert_eq!(r["projects"][0]["sessionCount"], 2)
    }
    #[test]
    fn more_recent_project_first() {
        let (a, b) = pair();
        place(&a, "late", 600, "/a");
        place(&b, "last", 800, "/b");
        let r = tree(&host(&a, &b), "");
        assert_eq!(r["projects"][0]["label"], "b");
        assert_eq!(r["projects"][1]["label"], "a")
    }
    fn paths(a: &str, b: &str) -> usize {
        let x = create();
        let y = create();
        place(&x, "x", 100, a);
        place(&y, "y", 200, b);
        size(&tree(&host(&x, &y), "")["projects"])
    }
    #[test]
    fn windows() {
        assert_eq!(paths(r"C:\Work\App", "c:/work/app/"), 1)
    }
    #[test]
    fn network_share() {
        assert_eq!(paths(r"\\server\Share\App", "//SERVER/share/app"), 1)
    }
    #[test]
    fn posix_case() {
        assert_eq!(paths("/app/ABC", "/app/abc"), 2)
    }
    #[test]
    fn extra_separators() {
        assert_eq!(paths("/one//app/", "/one/app"), 1)
    }
    #[test]
    fn common_leaf() {
        assert_eq!(paths("/one/app", "/two/app"), 2)
    }
    #[test]
    fn other_drive() {
        assert_eq!(paths("C:/app", "D:/app"), 2)
    }
}
mod declared {
    use super::*;
    fn result(db: &Connection, query: &str) -> Value {
        let (a, b) = pair();
        let mut h = host(&a, &b);
        h.projects = Some(db);
        tree(&h, query)
    }
    #[test]
    fn user_label_wins_later() {
        let db = shared();
        declare(&db, "custom", "/code/app", "work");
        let r = result(&db, "");
        let p = &r["projects"][0];
        assert_eq!(size(&r["projects"]), 1);
        assert_eq!(p["label"], "custom");
        assert_eq!(p["color"], "red");
        assert_eq!(p["icon"], "rocket");
        assert_eq!(p["sessionCount"], 4)
    }
    #[test]
    fn user_label_wins_earlier() {
        let db = shared();
        declare(&db, "ours", "/code/app", "default");
        let r = result(&db, "");
        let p = &r["projects"][0];
        assert_eq!(p["id"], "ours");
        assert_eq!(p["previewSessions"][0]["id"], "fourth")
    }
    #[test]
    fn separate_ids_one_folder() {
        let db = shared();
        declare(&db, "one", "/code/app", "default");
        declare(&db, "two", "/code/app", "work");
        let r = result(&db, "");
        assert_eq!(size(&r["projects"]), 1);
        assert_eq!(r["projects"][0]["id"], "one")
    }
    #[test]
    fn shared_project() {
        let db = shared();
        declare(&db, "ours", "/code/app", "default");
        db.execute("INSERT INTO project_agents VALUES('ours','work',1)", [])
            .unwrap();
        let r = result(&db, "");
        assert_eq!(size(&r["projects"]), 1);
        assert_eq!(r["projects"][0]["totalTokens"], 20)
    }
    #[test]
    fn hidden_name() {
        let db = shared();
        declare(&db, "private", "/code/app", "work");
        assert!(!result(&db, "?profile=default")
            .to_string()
            .contains("private"))
    }
    #[test]
    fn unrelated_profile() {
        let db = shared();
        declare(&db, "private", "/else", "outside");
        assert_eq!(size(&result(&db, "")["projects"]), 1)
    }
    #[test]
    fn archived() {
        let db = shared();
        declare(&db, "private", "/code/app", "work");
        db.execute("UPDATE projects SET archived=1", []).unwrap();
        assert!(!result(&db, "").to_string().contains("private"))
    }
    #[test]
    fn empty_group() {
        let db = shared();
        declare(&db, "empty", "/else", "work");
        let r = result(&db, "");
        assert_eq!(r["projects"][1]["sessionCount"], 0);
        assert_eq!(r["projects"][1]["label"], "empty")
    }
    #[test]
    fn zero_limit_preserves_groups() {
        let db = shared();
        declare(&db, "empty", "/else", "work");
        let r = result(&db, "?session_limit=0");
        assert_eq!(r["scoped_session_ids"], json!([]));
        assert_eq!(size(&r["projects"]), 1)
    }
    #[test]
    fn longest_folder() {
        let db = shared();
        declare(&db, "outer", "/code", "work");
        declare(&db, "inner", "/code/app", "work");
        let r = result(&db, "?profile=work");
        assert_eq!(r["projects"][0]["id"], "inner");
        assert_eq!(r["projects"][1]["sessionCount"], 0)
    }
    #[test]
    fn folder_boundary() {
        let db = shared();
        declare(&db, "other", "/code/a", "work");
        assert_eq!(size(&result(&db, "?profile=work")["projects"]), 2)
    }
    #[test]
    fn secondary_folder() {
        let db = shared();
        declare(&db, "other", "/else", "work");
        db.execute(
            "INSERT INTO project_folders(project_id,path,added_at) VALUES('other','/code',1)",
            [],
        )
        .unwrap();
        assert_eq!(result(&db, "?profile=work")["projects"][0]["id"], "other")
    }
    #[test]
    fn explicit_assignment() {
        let (a, b) = pair();
        let db = shared();
        declare(&db, "other", "/else", "work");
        b.execute("UPDATE sessions SET project_id='other'", [])
            .unwrap();
        let mut h = host(&a, &b);
        h.projects = Some(&db);
        let r = tree(&h, "?profile=work");
        assert_eq!(size(&r["projects"]), 1);
        assert_eq!(r["projects"][0]["id"], "other")
    }
    #[test]
    fn detached() {
        let (a, b) = pair();
        let db = shared();
        declare(&db, "ours", "/code/app", "work");
        b.execute("UPDATE sessions SET project_id=''", []).unwrap();
        let mut h = host(&a, &b);
        h.projects = Some(&db);
        let r = tree(&h, "?profile=work");
        assert_eq!(r["projects"][0]["isNoProject"], true)
    }
    #[test]
    fn read_only() {
        let db = shared();
        declare(&db, "ours", "/code/app", "work");
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        assert_eq!(result(&db, "")["projects"][0]["id"], "ours")
    }
}

const URL: &str = "https://github.com/example-org/repo.rs/pull/123";
fn message(db: &Connection, id: &str, v: Value) {
    db.execute(
        "INSERT INTO messages VALUES(?,?)",
        params![id, v.to_string()],
    )
    .unwrap();
}
fn tool(output: &str) -> Value {
    json!({"role":"tool","content":json!({"output":output}).to_string()})
}
fn scan(h: &ProfileProjects<'_>, query: &str, ids: Value) -> Value {
    call(
        h,
        &format!("{LINKS}{query}"),
        Some(&principal(None)),
        Some(json!({"ids":ids})),
    )
    .unwrap()
}
mod links {
    use super::*;
    fn check(msg: Value) -> Value {
        let a = create();
        let b = create();
        add(&a, "a", 1, "cli");
        message(&a, "a", msg);
        scan(&host(&a, &b), "", json!(["a"]))["pull_requests"]["a"].take()
    }
    #[test]
    fn parsed() {
        assert_eq!(check(tool(URL)), json!({"number":123,"url":URL}))
    }
    #[test]
    fn whitespace() {
        assert_eq!(check(tool(&format!("\n {URL}\t\n")))["url"], URL)
    }
    #[test]
    fn trailing_slash() {
        let u = format!("{URL}/");
        assert_eq!(check(tool(&u))["url"], u)
    }
    #[test]
    fn leading_zero() {
        assert_eq!(check(tool("https://github.com/x/y/pull/0009"))["number"], 9)
    }
    #[test]
    fn name_chars() {
        assert_eq!(
            check(tool("https://github.com/x-y.z/a_b/pull/4"))["number"],
            4
        )
    }
    macro_rules! reject{
    ($($name:ident:$url:expr),+$(,)?)=>{$(#[test]fn $name(){assert!(check(tool($url.as_ref())).is_null())})+}
}
    reject! {
        prose:format!("See {URL}"),
        suffix:format!("{URL} merged"),
        comments:format!("{URL}#issuecomment-x"),
        query:format!("{URL}?a=b"),
        files:format!("{URL}/files"),
        several:format!("{URL}\n{URL}"),
        port:"https://github.com:8080/a/b/pull/1",
        foreign_host:"https://github.com.invalid/a/b/pull/1",
        http:"http://github.com/a/b/pull/1",
        issue:"https://github.com/a/b/issues/1",
        invalid:"https://github.com/a/b/pull/-1",
        huge:"https://github.com/a/b/pull/18446744073709551616",
        missing_owner:"https://github.com//b/pull/1",
        nested:"https://github.com/a/b/c/pull/1",
        auth:"https://user@github.com/a/b/pull/1",
        text:"https://github.com/a/b/pull/foo",
    }
    #[test]
    fn other_roles() {
        for role in ["user", "system", "assistant", "function", "Tool", ""] {
            let mut m = tool(URL);
            m["role"] = role.into();
            assert!(check(m).is_null())
        }
    }
    #[test]
    fn hidden() {
        let mut m = tool(URL);
        m["display_kind"] = "hidden".into();
        assert!(check(m).is_null())
    }
    #[test]
    fn model_only() {
        let mut m = tool(URL);
        m["display_metadata"] = json!({"model_only":true});
        assert!(check(m).is_null())
    }
    #[test]
    fn raw_text() {
        assert!(check(json!({"role":"tool","content":URL})).is_null())
    }
    #[test]
    fn object() {
        assert!(check(json!({"role":"tool","content":{"output":URL}})).is_null())
    }
    #[test]
    fn other_field() {
        assert!(check(json!({"role":"tool","content":json!({"stderr":URL}).to_string()})).is_null())
    }
    #[test]
    fn non_string() {
        assert!(
            check(json!({"role":"tool","content":json!({"output":[URL]}).to_string()})).is_null()
        )
    }
    #[test]
    fn last_valid() {
        let (a, b) = pair();
        message(&a, "first", tool(URL));
        message(&a, "first", tool(&format!("{URL}4")));
        message(&a, "first", tool(&format!("{URL} extra")));
        assert_eq!(
            scan(&host(&a, &b), "", json!(["first"]))["pull_requests"]["first"]["number"],
            1234
        )
    }
    #[test]
    fn corrupt_row() {
        let (a, b) = pair();
        a.execute("INSERT INTO messages VALUES('first','{bad /pull/')", [])
            .unwrap();
        message(&a, "first", tool(URL));
        assert_eq!(
            scan(&host(&a, &b), "", json!(["first"]))["pull_requests"]["first"]["number"],
            123
        )
    }
    #[test]
    fn orphan() {
        let (a, b) = pair();
        message(&a, "missing", tool(URL));
        assert_eq!(
            scan(&host(&a, &b), "", json!(["missing"])),
            json!({"scanned":["missing"],"pull_requests":{}})
        )
    }
    #[test]
    fn unrelated() {
        let (a, b) = pair();
        message(&a, "first", tool(URL));
        assert_eq!(
            scan(&host(&a, &b), "", json!(["third"]))["pull_requests"],
            json!({})
        )
    }
    #[test]
    fn binding() {
        let a = create();
        let b = create();
        let id = "a' OR true --";
        add(&a, id, 1, "cli");
        message(&a, id, tool(URL));
        assert_eq!(
            scan(&host(&a, &b), "", json!([id]))["pull_requests"][id]["url"],
            URL
        )
    }
    #[test]
    fn several_profiles() {
        let (a, b) = pair();
        message(&a, "first", tool(URL));
        message(&b, "second", tool(&format!("{URL}5")));
        let r = scan(&host(&a, &b), "", json!(["first", "second"]));
        assert_eq!(r["pull_requests"]["first"]["number"], 123);
        assert_eq!(r["pull_requests"]["second"]["number"], 1235)
    }
    #[test]
    fn scoped() {
        let (a, b) = pair();
        message(&a, "first", tool(URL));
        message(&b, "second", tool(URL));
        let r = scan(&host(&a, &b), "?profile=work", json!(["first", "second"]));
        assert_eq!(
            r["pull_requests"],
            json!({"second":{"url":URL,"number":123}})
        )
    }
    #[test]
    fn stable_ids() {
        let (a, b) = pair();
        let r = scan(
            &host(&a, &b),
            "",
            json!(["third", "", "first", "third", "gone", ""]),
        );
        assert_eq!(r["scanned"], json!(["third", "first", "gone"]))
    }
    #[test]
    fn empty() {
        let (a, b) = pair();
        assert_eq!(
            scan(&host(&a, &b), "", json!([])),
            json!({"scanned":[],"pull_requests":{}})
        )
    }
    #[test]
    fn default_ids() {
        let (a, b) = pair();
        assert_eq!(
            call(
                &host(&a, &b),
                LINKS,
                Some(&principal(None)),
                Some(json!({}))
            )
            .unwrap()["scanned"],
            json!([])
        )
    }
    #[test]
    fn bad_ids() {
        let (a, b) = pair();
        for ids in [
            json!("a"),
            json!([false]),
            json!({"id":"first"}),
            json!([1]),
        ] {
            assert_eq!(
                call(
                    &host(&a, &b),
                    LINKS,
                    Some(&principal(None)),
                    Some(json!({"ids":ids}))
                ),
                Err(422)
            )
        }
    }
    #[test]
    fn limit_after_duplicates() {
        let (a, b) = pair();
        message(&a, "first", tool(URL));
        message(&a, "third", tool(URL));
        let mut ids: Vec<_> = (0..1999).map(|i| i.to_string()).collect();
        ids.extend(["0".into(), "first".into(), "third".into()]);
        let r = scan(&host(&a, &b), "", json!(ids));
        assert_eq!(size(&r["scanned"]), 2000);
        assert_eq!(
            r["pull_requests"],
            json!({"first":{"url":URL,"number":123}})
        )
    }
    #[test]
    fn read_only() {
        let (a, b) = pair();
        message(&a, "first", tool(URL));
        a.execute_batch("PRAGMA query_only=ON").unwrap();
        assert_eq!(
            scan(&host(&a, &b), "", json!(["first"]))["pull_requests"]["first"]["number"],
            123
        )
    }
}
mod boundaries {
    use super::*;
    fn both(
        h: &ProfileProjects<'_>,
        suffix: &str,
        p: Option<&Principal>,
    ) -> [Result<Value, u16>; 2] {
        [
            call(h, &format!("{TREE}{suffix}"), p, None),
            call(
                h,
                &format!("{LINKS}{suffix}"),
                p,
                Some(json!({"ids":["first","second"]})),
            ),
        ]
    }
    #[test]
    fn anonymous() {
        let (a, b) = pair();
        assert_eq!(both(&host(&a, &b), "", None), [Err(401), Err(401)])
    }
    #[test]
    fn must_select() {
        let (a, b) = pair();
        let p = principal(Some("work"));
        for q in ["", "?profile=all", "?profile=default"] {
            assert_eq!(both(&host(&a, &b), q, Some(&p)), [Err(403), Err(403)])
        }
    }
    #[test]
    fn reserved() {
        let (a, b) = pair();
        assert_eq!(
            both(&host(&a, &b), "?profile=all", Some(&principal(Some("all")))),
            [Err(403), Err(403)]
        )
    }
    #[test]
    fn granted() {
        let (a, b) = pair();
        message(&a, "first", tool(URL));
        message(&b, "second", tool(URL));
        let [t, l] = both(
            &host(&a, &b),
            "?profile=work",
            Some(&principal(Some("work"))),
        );
        assert_eq!(
            t.unwrap()["scoped_session_ids"],
            json!(["fourth", "second"])
        );
        assert_eq!(
            l.unwrap()["pull_requests"],
            json!({"second":{"url":URL,"number":123}})
        )
    }
    #[test]
    fn no_peer() {
        let (a, b) = pair();
        let mut p = principal(None);
        for source in [
            Source::Peer,
            Source::Activation,
            Source::Webhook,
            Source::RoomGrant,
            Source::SocketTicket,
        ] {
            p.source = source;
            assert!(both(&host(&a, &b), "", Some(&p)).iter().all(Result::is_err))
        }
    }
    #[test]
    fn collection_still_available() {
        let (a, b) = pair();
        let r = call(
            &host(&a, &b),
            "/api/profiles/sessions",
            Some(&principal(None)),
            None,
        )
        .unwrap();
        assert_eq!(size(&r["sessions"]), 4)
    }
    #[test]
    fn unknown() {
        let (a, b) = pair();
        assert_eq!(
            tree(&host(&a, &b), "?profile=missing")["projects"],
            json!([])
        )
    }
    #[test]
    fn malformed_limits() {
        let (a, b) = pair();
        for q in ["?preview_limit=bad", "?session_limit=false"] {
            assert_eq!(
                call(
                    &host(&a, &b),
                    &format!("{TREE}{q}"),
                    Some(&principal(None)),
                    None
                ),
                Err(422)
            )
        }
    }
    fn invisible(sql: &str) {
        let (a, b) = pair();
        a.execute_batch(sql).unwrap();
        message(&a, "first", tool(URL));
        let h = host(&a, &b);
        let r = tree(&h, "");
        assert_eq!(r["scoped_session_ids"], json!(["fourth", "second"]));
        assert_eq!(scan(&h, "", json!(["first"]))["pull_requests"], json!({}))
    }
    #[test]
    fn different_owner() {
        invisible("UPDATE sessions SET profile_name='other'")
    }
    #[test]
    fn hidden() {
        invisible("UPDATE sessions SET hidden=1")
    }
    #[test]
    fn deleted() {
        invisible("UPDATE sessions SET archived=2")
    }
    #[test]
    fn archived_still_searchable() {
        let (a, b) = pair();
        a.execute_batch("UPDATE sessions SET archived=1").unwrap();
        message(&a, "first", tool(URL));
        let h = host(&a, &b);
        assert_eq!(tree(&h, "")["projects"][0]["sessionCount"], 2);
        assert_eq!(
            scan(&h, "", json!(["first"]))["pull_requests"]["first"]["url"],
            URL
        )
    }
    #[test]
    fn gateway_sources() {
        let (a, b) = pair();
        for source in [
            "kanban",
            "cron",
            "slack",
            "telegram",
            "api_server",
            "discord",
            "oneshot",
        ] {
            add(&a, source, 999, source)
        }
        assert_eq!(
            tree(&host(&a, &b), "?session_limit=1")["scoped_session_ids"],
            json!(["third", "fourth"])
        )
    }
    #[test]
    fn unavailable() {
        let (a, b) = pair();
        let mut h = host(&a, &b);
        h.sessions
            .profiles
            .insert("work".into(), ProfileStore::Unavailable);
        let r = call(&h, TREE, Some(&principal(None)), None).unwrap();
        assert_eq!(
            r["errors"],
            json!([{"profile":"work","error":"project tree unavailable"}])
        );
        assert_eq!(r["scoped_session_ids"], json!(["third", "first"]))
    }
    #[test]
    fn missing_tables() {
        let bad = Connection::open_in_memory().unwrap();
        let b = create();
        add(&b, "b", 1, "cli");
        message(&b, "b", tool(URL));
        let h = host(&bad, &b);
        let r = call(&h, TREE, Some(&principal(None)), None).unwrap();
        assert_eq!(size(&r["errors"]), 1);
        assert_eq!(r["scoped_session_ids"], json!(["b"]));
        assert_eq!(scan(&h, "", json!(["b"]))["pull_requests"]["b"]["url"], URL)
    }
    #[test]
    fn empty_store() {
        let (a, b) = pair();
        let mut h = host(&a, &b);
        h.sessions
            .profiles
            .insert("work".into(), ProfileStore::Empty);
        assert_eq!(
            tree(&h, "")["scoped_session_ids"],
            json!(["third", "first"])
        )
    }
    #[test]
    fn skipped_preview_not_loaded() {
        let (a, b) = pair();
        a.execute(
            "UPDATE messages SET body='broken' WHERE session_id='first'",
            [],
        )
        .unwrap();
        assert_eq!(
            tree(&host(&a, &b), "?preview_limit=1")["projects"][0]["sessionCount"],
            4
        )
    }
}
