#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/profile_editor.rs"]
pub mod editor;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/profile_roster.rs"]
pub mod support;
use fixture::{json, Value};
use support::*;

use fixture::{append, params, POLICY_PREFIX};
fn fields(db: &Connection) -> Value {
    roster::fields(db, Some("owner")).unwrap()
}
fn store() -> (Panel, Connection) {
    let panel = setup();
    let db = db_at(&panel.home());
    session(&db, "main", "owner", "cli", 12.);
    (panel, db)
}
fn chat(db: &Connection) {
    db.execute(
        "UPDATE sessions SET title='Bot Chat',hidden=1 WHERE id='main'",
        [],
    )
    .unwrap();
}
fn compress(db: &Connection, user: &str) {
    session(db, "next", user, "cli", 20.);
    db.execute_batch("UPDATE sessions SET end_reason='compression' WHERE id='main';
 UPDATE sessions SET parent_session_id='main',hidden=1,title='next title',row_count=4 WHERE id='next'").unwrap();
    append(
        db,
        "next",
        json!({"role":"assistant","content":"new content"}),
    );
}
fn receipt(db: &Connection, tip: &str) {
    db.execute(
        "INSERT INTO state_meta VALUES(?,?)",
        params![
            format!("{POLICY_PREFIX}main"),
            json!({"session_id":"main","lineage":["main",tip],"entry":{"session_id":tip}})
                .to_string()
        ],
    )
    .unwrap();
}
#[test]
fn empty() {
    let a = setup();
    let db = db_at(&a.home());
    assert_eq!(
        fields(&db),
        json!({"last_session":null,"canonical_session":null,"worker_session":null})
    );
}
#[test]
fn owner_only() {
    let (_a, db) = store();
    session(&db, "foreign", "b", "cli", 14.);
    session(&db, "other-worker", "b", "tool", 18.);
    let r = fields(&db);
    assert_eq!(r["last_session"]["id"], "main");
    assert!(r["worker_session"].is_null());
    assert_eq!(
        roster::fields(&db, None).unwrap()["last_session"]["id"],
        "foreign"
    );
}
#[test]
fn empty_subject() {
    let (_a, db) = store();
    assert!(roster::fields(&db, Some(" ")).is_err());
}
#[test]
fn non_local() {
    let (_a, db) = store();
    db.execute("UPDATE sessions SET chat_id='remote'", [])
        .unwrap();
    assert!(fields(&db)["last_session"].is_null());
}
#[test]
fn legacy_receipt() {
    let (_a, db) = store();
    db.execute_batch("UPDATE sessions SET chat_id='old'; INSERT INTO state_meta VALUES('gateway.local_legacy.v1:old','{}')").unwrap();
    assert_eq!(fields(&db)["last_session"]["id"], "main");
}
#[test]
fn newest_worker() {
    let (_a, db) = store();
    for (id, src, t) in [
        ("w1", "tool", 16.),
        ("w2", " KANBAN ", 20.),
        ("w3", "oneshot", 17.),
    ] {
        session(&db, id, "owner", src, t);
    }
    let r = fields(&db);
    assert_eq!(r["worker_session"]["source"], "kanban");
    assert_eq!(r["worker_session"]["id"], "w2");
    assert_eq!(r["last_session"]["id"], "main");
}
#[test]
fn archived_and_hidden() {
    let (_a, db) = store();
    session(&db, "hidden", "owner", "cli", 20.);
    session(&db, "w", "owner", "tool", 18.);
    db.execute_batch("UPDATE sessions SET hidden=1 WHERE id='hidden';UPDATE sessions SET archived=1 WHERE id='w'").unwrap();
    let r = fields(&db);
    assert_eq!(r["last_session"]["id"], "main");
    assert!(r["worker_session"].is_null());
}
#[test]
fn latest_dialogue() {
    let (_a, db) = store();
    for msg in [
        json!({"role":"user","content":"first"}),
        json!({"role":"assistant","content":"  日本語\t  abc\n本文  "}),
        json!({"role":"tool","content":"SECRET"}),
        json!({"role":"assistant","content":"hidden","active":false}),
        json!({"role":"user","content":" \t "}),
    ] {
        append(&db, "main", msg);
    }
    assert_eq!(fields(&db)["last_session"]["preview"], "日本語 abc 本文");
}
#[test]
fn bounded_unicode() {
    let (_a, db) = store();
    for n in [80, 81] {
        append(&db, "main", json!({"role":"user","content":"春".repeat(n)}));
        assert_eq!(
            fields(&db)["last_session"]["preview"],
            format!("{}{}", "春".repeat(80), if n == 80 { "" } else { "..." })
        );
    }
}
#[test]
fn canonical_hidden() {
    let (_a, db) = store();
    chat(&db);
    let r = fields(&db);
    assert!(r["last_session"].is_null());
    assert_eq!(r["canonical_session"]["id"], "main");
    assert_eq!(r["canonical_session"]["resolved_id"], "main");
}
#[test]
fn canonical_archived() {
    let (_a, db) = store();
    chat(&db);
    db.execute(
        "UPDATE sessions SET archived=1,end_reason='ws_orphan_reap'",
        [],
    )
    .unwrap();
    assert!(fields(&db)["canonical_session"].is_null());
    assert_eq!(
        db.query_row("SELECT archived FROM sessions", [], |r| r.get::<_, i32>(0))
            .unwrap(),
        1
    );
}
#[test]
fn worker_cannot_be_canonical() {
    let (_a, db) = store();
    chat(&db);
    db.execute("UPDATE sessions SET source='tool'", []).unwrap();
    assert!(fields(&db)["canonical_session"].is_null());
}
#[test]
fn canonical_outside_window() {
    let (_a, db) = store();
    chat(&db);
    for i in 0..32 {
        session(&db, &format!("s{i}"), "owner", "cli", 20. + f64::from(i));
    }
    let r = fields(&db);
    assert_eq!(r["canonical_session"]["id"], "main");
    assert_eq!(r["last_session"]["id"], "s31");
}
#[test]
fn compression() {
    let (_a, db) = store();
    compress(&db, "owner");
    let r = &fields(&db)["last_session"];
    assert_eq!(r["id"], "main");
    assert_eq!(r["resolved_id"], "next");
    assert_eq!(r["preview"], "new content");
    assert_eq!(r["message_count"], 4);
    assert_eq!(r["last_active"], 20.);
}
#[test]
fn chat_compression() {
    let (_a, db) = store();
    chat(&db);
    compress(&db, "owner");
    let r = &fields(&db)["canonical_session"];
    assert_eq!(r["title"], "next title");
    assert_eq!(r["root_title"], "Bot Chat");
}
#[test]
fn branch_not_tip() {
    let (_a, db) = store();
    compress(&db, "owner");
    db.execute(
        "UPDATE sessions SET model_config=? WHERE id='next'",
        [json!({"_branched_from":"main"}).to_string()],
    )
    .unwrap();
    assert_eq!(fields(&db)["last_session"]["resolved_id"], "main");
}
#[test]
fn foreign_tip() {
    let (_a, db) = store();
    compress(&db, "else");
    assert!(fields(&db)["last_session"].is_null());
    chat(&db);
    assert!(fields(&db)["canonical_session"].is_null());
}
#[test]
fn local_reset() {
    let (_a, db) = store();
    chat(&db);
    session(&db, "fresh", "owner", "cli", 14.);
    receipt(&db, "fresh");
    db.execute(
        "UPDATE sessions SET end_reason='session_reset' WHERE id='main'",
        [],
    )
    .unwrap();
    let r = &fields(&db)["canonical_session"];
    assert_eq!(r["id"], "main");
    assert_eq!(r["resolved_id"], "fresh");
    assert_eq!(r["title"], "Bot Chat");
}
#[test]
fn foreign_reset() {
    let (_a, db) = store();
    chat(&db);
    session(&db, "foreign", "other", "cli", 20.);
    receipt(&db, "foreign");
    assert!(fields(&db)["canonical_session"].is_null());
}
#[test]
fn missing_target() {
    let (_a, db) = store();
    chat(&db);
    receipt(&db, "missing");
    assert!(fields(&db)["canonical_session"].is_null());
}
#[test]
fn locked_store() {
    let (mut a, db) = store();
    db.execute_batch("BEGIN EXCLUSIVE").unwrap();
    assert!(a.rows()[0]["last_session"].is_null());
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(a.rows()[0]["last_session"]["id"], "main");
}
#[test]
fn wrong_app() {
    let (mut a, db) = store();
    db.execute_batch("PRAGMA application_id=0").unwrap();
    assert!(a.rows()[0]["last_session"].is_null());
}
#[test]
fn nested_snapshot() {
    let (_a, db) = store();
    db.execute_batch("BEGIN").unwrap();
    assert_eq!(fields(&db)["last_session"]["id"], "main");
    assert!(!db.is_autocommit());
    db.execute_batch("ROLLBACK").unwrap();
}
#[test]
fn cached_copy() {
    let mut a = setup();
    let h = a.home();
    let r = reader();
    let mut v = a.cache.metadata(&h, &r, || Some(json!({"a":[1]}))).unwrap();
    v["a"][0] = json!(2);
    assert_eq!(a.cache.metadata(&h, &r, || panic!()).unwrap()["a"][0], 1);
}
#[test]
fn no_signature() {
    let mut a = setup();
    let h = a.home();
    for i in 0..2 {
        assert_eq!(
            a.cache.sessions(&h, &reader(), || Some(json!(i))),
            Some(json!(i))
        );
    }
}
#[test]
fn fresh_store_not_cached() {
    let mut a = setup();
    let h = a.home();
    fs::write(h.join("state.db"), "new").unwrap();
    for i in 0..2 {
        assert_eq!(
            a.cache.sessions(&h, &reader(), || Some(json!(i))),
            Some(json!(i))
        );
    }
}
#[test]
fn wal_change() {
    let mut a = setup();
    let h = a.home();
    let file = h.join("state.db");
    let wal = h.join("state.db-wal");
    fs::write(&file, "stable").unwrap();
    age(&file);
    let r = reader();
    a.cache.sessions(&h, &r, || Some(json!(1)));
    fs::write(&wal, "").unwrap();
    assert_eq!(a.cache.sessions(&h, &r, || panic!()), Some(json!(1)));
    fs::write(&wal, "data").unwrap();
    age(&wal);
    assert_eq!(a.cache.sessions(&h, &r, || Some(json!(2))), Some(json!(2)));
    fs::remove_file(&wal).unwrap();
    assert_eq!(a.cache.sessions(&h, &r, || Some(json!(3))), Some(json!(3)));
}
#[test]
fn separate_readers() {
    let mut a = setup();
    let h = a.home();
    let file = h.join("state.db");
    fs::write(&file, "x").unwrap();
    age(&file);
    let mut r = reader();
    for i in 0..4 {
        match i {
            1 => r.subject = "other".into(),
            2 => r.operator = true,
            3 => r.generation += 1,
            _ => {}
        }
        assert_eq!(a.cache.sessions(&h, &r, || Some(json!(i))), Some(json!(i)));
    }
}
#[test]
fn changed_during_load() {
    let mut a = setup();
    let h = a.home();
    let r = reader();
    a.cache.metadata(&h, &r, || {
        fs::write(h.join("profile.yaml"), "new").unwrap();
        Some(json!("old"))
    });
    assert_eq!(
        a.cache.metadata(&h, &r, || Some(json!("new"))),
        Some(json!("new"))
    );
}
#[test]
fn transient_error() {
    let mut a = setup();
    let h = a.home();
    let r = reader();
    assert!(a.cache.metadata(&h, &r, || None).is_none());
    assert_eq!(
        a.cache.metadata(&h, &r, || Some(json!("ok"))),
        Some(json!("ok"))
    );
}
