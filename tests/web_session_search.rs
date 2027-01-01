use amateras_agent::{
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_routers::sessions::SessionSearch,
        web_server_app::{App, Request},
    },
    persistence::sqlite::conversation::_store::{search, sql_common},
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

fn open() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,updated_at INTEGER,row_count INTEGER DEFAULT 0,
        archived INTEGER DEFAULT 0,input_tokens INTEGER DEFAULT 2,output_tokens INTEGER DEFAULT 3,tool_call_count INTEGER DEFAULT 1);
        CREATE TABLE messages(session_id TEXT,body TEXT);").unwrap();
    sql_common::ensure_store_schema(&db).unwrap();
    db
}
fn add(db: &Connection, id: &str, title: &str) {
    db.execute(
        "INSERT INTO sessions(id,title,source,model,started_at) VALUES(?,?,'cli','test',500)",
        [id, title],
    )
    .unwrap();
}
fn msg(db: &Connection, id: &str, role: &str, text: &str) {
    db.execute(
        "INSERT INTO messages VALUES(?,?)",
        params![
            id,
            json!({"role":role,"content":text,"timestamp":800}).to_string()
        ],
    )
    .unwrap();
    db.execute("UPDATE sessions SET row_count=row_count+1 WHERE id=?", [id])
        .unwrap();
}
fn fixture() -> Connection {
    let db = open();
    add(&db, "alpha", "writing");
    msg(&db, "alpha", "user", "first example");
    msg(&db, "alpha", "assistant", "second example");
    add(&db, "beta", "example");
    add(&db, "example", "other");
    db
}
fn call(db: &Connection, q: &str, profile: Option<&str>) -> Result<Value, u16> {
    let principal = Principal {
        user: "alice".into(),
        source: Source::Session,
        provider: "local".into(),
        profile: profile.map(String::from),
        local_owner: false,
    };
    let origin = "https://app.example";
    let url = format!("/api/sessions/search?{q}");
    let request = Request {
        method: "GET",
        target: &url,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: None,
        principal: Some(&principal),
    };
    App::new(origin, "", 4096, "webapp").unwrap().dispatch(
        request,
        &[][..],
        &SessionSearch {
            db,
            profile: "work",
            now: 1000.,
        },
    )
}
fn rows(db: &Connection, q: &str) -> Vec<Value> {
    call(db, &format!("q={q}"), None).unwrap()["results"]
        .as_array()
        .unwrap()
        .clone()
}
fn ids(db: &Connection, q: &str) -> Vec<String> {
    rows(db, q)
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_owned())
        .collect()
}
#[test]
fn empty() {
    assert!(rows(&fixture(), "").is_empty())
}
#[test]
fn blank() {
    assert!(rows(&fixture(), "+%20+").is_empty())
}
#[test]
fn absent() {
    assert_eq!(call(&fixture(), "", None).unwrap(), json!({"results":[]}))
}
#[test]
fn unknown() {
    assert!(rows(&fixture(), "absent").is_empty())
}
#[test]
fn priority() {
    assert_eq!(ids(&fixture(), "example"), ["example", "alpha", "beta"])
}
#[test]
fn prefix() {
    assert_eq!(ids(&fixture(), "fir"), ["alpha"])
}
#[test]
fn wildcard() {
    assert_eq!(ids(&fixture(), "fir*"), ["alpha"])
}
#[test]
fn quoted() {
    assert_eq!(ids(&fixture(), "%22first+example%22"), ["alpha"])
}
#[test]
fn words() {
    assert_eq!(ids(&fixture(), "second+exam"), ["alpha"])
}
#[test]
fn same_message() {
    assert!(ids(&fixture(), "first+second").is_empty())
}
#[test]
fn role() {
    assert_eq!(rows(&fixture(), "second")[0]["role"], "assistant")
}
#[test]
fn id_fallback() {
    assert_eq!(rows(&fixture(), "beta")[0]["snippet"], "Session ID: beta")
}
#[test]
fn title_fallback() {
    assert_eq!(
        rows(&fixture(), "example")[2]["snippet"],
        "Session title matched: example"
    )
}
#[test]
fn case_insensitive() {
    assert_eq!(ids(&fixture(), "WRITING"), ["alpha"])
}
#[test]
fn exact_id() {
    let db = fixture();
    add(&db, "alpha2", "other");
    db.execute("UPDATE sessions SET started_at=999 WHERE id='alpha2'", [])
        .unwrap();
    assert_eq!(ids(&db, "alpha"), ["alpha", "alpha2"])
}
#[test]
fn limit() {
    assert_eq!(ids(&fixture(), "example&limit=1"), ["example"])
}
#[test]
fn default_limit() {
    assert_eq!(ids(&fixture(), "example&limit=0").len(), 3)
}
#[test]
fn negative_limit() {
    assert_eq!(ids(&fixture(), "example&limit=-3"), ["example"])
}
#[test]
fn upper_limit() {
    let db = open();
    for n in 0..103 {
        add(&db, &format!("key-{n}"), "")
    }
    assert_eq!(rows(&db, "key&limit=200").len(), 100)
}
#[test]
fn bad_limit() {
    assert_eq!(call(&fixture(), "q=example&limit=no", None), Err(422))
}
#[test]
fn long_query() {
    assert_eq!(
        call(&fixture(), &format!("q={}", "a".repeat(2049)), None),
        Err(422)
    )
}
#[test]
fn foreign_profile() {
    assert_eq!(
        call(&fixture(), "q=example&profile=personal", None),
        Err(403)
    )
}
#[test]
fn wrong_principal() {
    assert_eq!(call(&fixture(), "q=example", Some("personal")), Err(403))
}
#[test]
fn profile() {
    let v = &rows(&fixture(), "first&profile=work")[0];
    assert_eq!(v["profile"], "work");
    assert_eq!(v["is_default_profile"], false)
}
#[test]
fn single_source() {
    assert!(ids(&fixture(), "example&source=desktop").is_empty())
}
#[test]
fn many_sources() {
    assert_eq!(ids(&fixture(), "example&sources=desktop%2C+cli").len(), 3)
}
#[test]
fn precedence() {
    assert!(ids(&fixture(), "example&source=desktop&sources=cli").is_empty())
}
#[test]
fn exclusions() {
    assert!(ids(&fixture(), "example&exclude_sources=cli").is_empty())
}
#[test]
fn summary() {
    let v = &rows(&fixture(), "alpha")[0];
    assert_eq!(v["message_count"], 2);
    assert_eq!(v["preview"], "first example");
    assert_eq!(v["last_active"], 800.);
    assert_eq!(v["is_active"], true);
    assert_eq!(v["input_tokens"], 2);
    assert_eq!(v["output_tokens"], 3);
    assert_eq!(v["tool_call_count"], 1);
    assert_eq!(v["session_id"], "alpha");
    assert_eq!(v["lineage_root"], "alpha")
}
#[test]
fn inactive() {
    assert_eq!(rows(&fixture(), "beta")[0]["is_active"], false)
}
#[test]
fn ended() {
    let db = fixture();
    db.execute("UPDATE sessions SET ended_at=990", []).unwrap();
    assert_eq!(rows(&db, "first")[0]["is_active"], false)
}
#[test]
fn hidden() {
    let db = fixture();
    db.execute("UPDATE sessions SET hidden=1 WHERE id='alpha'", [])
        .unwrap();
    for q in ["alpha", "first", "writing"] {
        assert!(rows(&db, q).is_empty())
    }
}
#[test]
fn hidden_message() {
    let db = fixture();
    db.execute(
        "UPDATE messages SET body=json_set(body,'$.display_kind','hidden')",
        [],
    )
    .unwrap();
    assert!(rows(&db, "first").is_empty());
    assert!(!rows(&db, "alpha")[0].to_string().contains("first"))
}
#[test]
fn archive() {
    let db = fixture();
    db.execute("UPDATE sessions SET archived=1", []).unwrap();
    assert_eq!(rows(&db, "first")[0]["archived"], true)
}
#[test]
fn removed() {
    let db = fixture();
    db.execute("UPDATE sessions SET archived=2", []).unwrap();
    assert!(rows(&db, "example").is_empty())
}
#[test]
fn privacy() {
    let db = fixture();
    db.execute(
        "UPDATE sessions SET system_prompt='secret',model_config='secret',user_id='secret'",
        [],
    )
    .unwrap();
    assert!(!rows(&db, "alpha")[0].to_string().contains("secret"));
    assert!(rows(&db, "secret").is_empty())
}
#[test]
fn japanese() {
    let db = fixture();
    msg(&db, "beta", "user", "開発の記録");
    assert_eq!(ids(&db, "%E9%96%8B%E7%99%BA"), ["beta"])
}
#[test]
fn indexed() {
    let db = fixture();
    search::ensure_search_schema(&db).unwrap();
    search::rebuild_search_index(&db).unwrap();
    db.execute_batch("PRAGMA query_only=1").unwrap();
    assert_eq!(ids(&db, "exam"), ["example", "alpha", "beta"])
}
fn chain() -> Connection {
    let db = fixture();
    db.execute_batch(
        "UPDATE sessions SET end_reason='compression',ended_at=810 WHERE id='alpha';
        UPDATE sessions SET parent_session_id='alpha',started_at=820 WHERE id='beta';",
    )
    .unwrap();
    db
}
#[test]
fn continuation() {
    let db = chain();
    let v = &rows(&db, "first")[0];
    assert_eq!(v["lineage_root"], "alpha");
    assert_eq!(v["session_id"], "beta");
    assert_eq!(v["title"], "example");
    assert_eq!(v["role"], "user")
}
#[test]
fn compressed_id() {
    assert_eq!(ids(&chain(), "alpha"), ["beta"])
}
#[test]
fn dedup() {
    assert_eq!(ids(&chain(), "example"), ["example", "beta"])
}
#[test]
fn fork() {
    let db = chain();
    db.execute(
        "UPDATE sessions SET model_config=? WHERE id='beta'",
        [r#"{"_forked_from":"alpha"}"#],
    )
    .unwrap();
    assert_eq!(ids(&db, "example"), ["example", "alpha", "beta"])
}
#[test]
fn delegate() {
    let db = chain();
    db.execute(
        "UPDATE sessions SET created_source='subagent' WHERE id='beta'",
        [],
    )
    .unwrap();
    assert_eq!(ids(&db, "example"), ["example", "alpha", "beta"])
}
#[test]
fn hidden_tip() {
    let db = chain();
    db.execute("UPDATE sessions SET hidden=1 WHERE id='beta'", [])
        .unwrap();
    assert!(rows(&db, "first").is_empty())
}
#[test]
fn missing_store() {
    let db = Connection::open_in_memory().unwrap();
    assert_eq!(call(&db, "q=test", None), Err(503));
    assert!(db.is_autocommit())
}
