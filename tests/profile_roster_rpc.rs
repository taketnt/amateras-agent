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

use client::{actor, AuthorityConnection, Handler};
#[test]
fn launch() {
    let mut a = setup();
    let r = a.send(json!({}));
    let row = &r["result"]["profiles"][0];
    assert_eq!(row["name"], "work", "{r}");
    assert_eq!(row["model"], "example");
    assert_eq!(row["provider"], "anthropic");
    assert_eq!(row["skill_count"], 8);
    assert_eq!(row["path"], a.home().to_str().unwrap());
    assert_eq!(r["result"]["install_id"], "install");
    assert_eq!(r["result"]["bot_mode_protocol"], true);
}
#[test]
fn readonly() {
    let mut a = setup();
    assert!(a.mount().call(&actor(&["read"]), LIST, &json!({})).is_ok());
}
#[test]
fn no_read() {
    let mut a = setup();
    assert!(a
        .mount()
        .call(&actor(&["control"]), LIST, &json!({}))
        .is_err());
    assert_eq!(a.owner.calls.get(), 0);
}
#[test]
fn no_implicit_switch() {
    let mut a = setup();
    assert!(a.send(json!({"profile":"other"})).get("error").is_some());
    assert_eq!(a.owner.calls.get(), 0);
}
#[test]
fn invalid_options() {
    for p in [
        json!({"include_sessions":"false"}),
        json!({"include_sessions":null}),
        json!({"name":"work"}),
    ] {
        let mut a = setup();
        assert!(a.send(p).get("error").is_some());
        assert_eq!(a.owner.calls.get(), 0);
    }
}
#[test]
fn invalid_scope() {
    for i in 0..3 {
        let mut a = setup();
        let s = &mut a.owner.scope;
        match i {
            0 => s.subject = "other".into(),
            1 => s.profile = "other".into(),
            _ => s.root = "relative".into(),
        };
        assert!(a.send(json!({})).get("error").is_some());
        assert_eq!(a.owner.parses.get(), 0);
    }
}
#[test]
fn revoked() {
    let mut a = setup();
    a.owner.revoke = true;
    let r = a.send(json!({}));
    assert!(r.get("result").is_none());
    assert!(!r.to_string().contains("example"));
}
#[test]
fn private_by_default() {
    let mut a = setup();
    a.add("other", json!({"description":"SECRET"}));
    assert_eq!(a.names(), ["work"]);
    assert_eq!(a.owner.parses.get(), 1);
}
#[test]
fn discovery_order() {
    let mut a = setup();
    a.owner.scope.discover = true;
    for name in ["z", "a", "BAD", ".hidden"] {
        a.add(name, json!({}));
    }
    assert_eq!(a.names(), ["work", "default", "a", "z"]);
}
#[test]
fn dedup_routes() {
    let mut a = setup();
    a.owner.scope.discover = true;
    a.add("a", json!({}));
    a.owner.scope.routes = ["a", "work", "default", "../bad", "missing"]
        .map(str::to_owned)
        .into();
    assert_eq!(a.names(), ["work", "default", "a"]);
}
#[test]
fn shell_and_deleted() {
    let mut a = setup();
    a.owner.scope.discover = true;
    let base = a.app.dir.join("profiles");
    fs::create_dir(base.join("empty")).unwrap();
    a.add("old", json!({}));
    fs::create_dir(base.join(".deleted")).unwrap();
    fs::write(base.join(".deleted/old"), "deleted").unwrap();
    assert_eq!(a.names(), ["work", "default"]);
}
#[test]
fn disappearing_launch() {
    let mut a = setup();
    fs::remove_file(a.home().join("profile.yaml")).unwrap();
    assert!(a.send(json!({})).get("error").is_some());
}
#[test]
fn public_fields() {
    let mut a = setup();
    a.add("work",json!({"display_name":"name","description":" note ","previous_names":["old","../bad",1],"token":"SECRET","_ui_meta_revisions":{"one":1,"bad":true,"neg":-3},"ui_meta":{"color":"red"}}));
    let row = &a.rows()[0];
    assert_eq!(row["display_name"], "name");
    assert_eq!(row["description"], "note");
    assert_eq!(row["previous_names"], json!(["old"]));
    assert_eq!(row["ui_meta_revisions"], json!({"one":1,"neg":0}));
    assert_eq!(row["ui_meta"]["color"], "red");
    assert!(!row.to_string().contains("SECRET"));
}
#[test]
fn malformed_document() {
    let mut a = setup();
    for doc in ["not json", "[]", "null"] {
        fs::write(a.home().join("profile.yaml"), doc).unwrap();
        let row = &a.rows()[0];
        assert_eq!(row["ui_meta_revisions"], json!({}));
        assert!(row.get("ui_meta").is_none());
    }
}
#[test]
fn bom() {
    let mut a = setup();
    fs::write(
        a.home().join("profile.yaml"),
        "\u{feff}{\"description\":\"ok\"}",
    )
    .unwrap();
    assert_eq!(a.rows()[0]["description"], "ok");
}
#[test]
fn avatar_independent() {
    let mut a = setup();
    let dir = a.home().join("assets");
    fs::create_dir(&dir).unwrap();
    assert_eq!(a.rows()[0]["has_avatar"], false);
    fs::write(dir.join("avatar.webp"), editor::WEBP).unwrap();
    assert_eq!(a.rows()[0]["has_avatar"], true);
    fs::remove_file(dir.join("avatar.webp")).unwrap();
    assert_eq!(a.rows()[0]["has_avatar"], false);
    assert_eq!(a.owner.parses.get(), 1);
}
#[test]
fn atomic_replace() {
    let mut a = setup();
    a.add("work", json!({"display_name":"abc"}));
    assert_eq!(a.rows()[0]["display_name"], "abc");
    let next = a.home().join("new");
    fs::write(&next, json!({"display_name":"def"}).to_string()).unwrap();
    fs::rename(next, a.home().join("profile.yaml")).unwrap();
    assert_eq!(a.rows()[0]["display_name"], "def");
    assert_eq!(a.owner.parses.get(), 2);
}
#[test]
fn generation() {
    let mut a = setup();
    a.rows();
    a.rows();
    a.owner.scope.generation += 1;
    a.rows();
    assert_eq!(a.owner.parses.get(), 2);
}
#[test]
fn machine_name() {
    let mut a = setup();
    a.owner.scope.profile = "default".into();
    let c =
        AuthorityConnection::new("default", "inst", &json!({"user_id":"owner"}), false).unwrap();
    let mut fetch = |bot: &str| {
        a.owner.bot = bot.into();
        a.mount().call(&c, LIST, &json!({})).unwrap()["profiles"][0].clone()
    };
    assert_eq!(fetch("")["display_name"], "Mac");
    assert_eq!(fetch("")["display_name_from_machine"], true);
    assert!(fetch("Bot").get("display_name_from_machine").is_none());
}
#[test]
fn no_db() {
    let mut a = setup();
    let row = &a.rows()[0];
    for k in ["last_session", "worker_session", "canonical_session"] {
        assert_eq!(row.get(k), Some(&Value::Null));
    }
    assert!(!a.home().join("state.db").exists());
}
#[test]
fn no_sessions_requested() {
    let mut a = setup();
    let row = &a.send(json!({"include_sessions":false}))["result"]["profiles"][0];
    for k in ["last_session", "worker_session", "canonical_session"] {
        assert!(row.get(k).is_none());
    }
}
#[test]
fn unreachable_sibling() {
    let mut a = setup();
    let dir = a.add("other", json!({"description":"demo"}));
    let db = db_at(&dir);
    session(&db, "SECRET", "owner", "cli", 10.);
    a.owner.scope.discover = true;
    let rows = a.rows();
    assert!(!rows.to_string().contains("SECRET"));
    let row = &rows[2];
    assert_eq!(row["description"], "demo");
    assert!(row.get("last_session").is_none());
    assert!(row["model"].is_null());
}
#[test]
fn reachable_sibling() {
    let mut a = setup();
    let dir = a.add("other", json!({}));
    let db = db_at(&dir);
    session(&db, "chat", "owner", "cli", 10.);
    session(&db, "SECRET", "other", "cli", 12.);
    a.owner.scope.routes.insert("other".into());
    let rows = a.rows();
    assert_eq!(rows[1]["last_session"]["id"], "chat", "{rows}");
    assert!(!rows.to_string().contains("SECRET"));
}
#[test]
fn corrupt_db() {
    let mut a = setup();
    fs::write(a.home().join("state.db"), "SECRET").unwrap();
    let row = &a.rows()[0];
    assert!(row["last_session"].is_null());
    assert!(!row.to_string().contains("SECRET"));
}
#[cfg(unix)]
#[test]
fn linked_sibling() {
    let mut a = setup();
    a.owner.scope.discover = true;
    std::os::unix::fs::symlink(a.home(), a.app.dir.join("profiles/alias")).unwrap();
    assert_eq!(a.names(), ["work", "default"]);
}
#[cfg(unix)]
#[test]
fn linked_metadata() {
    let mut a = setup();
    let dir = a.add("other", json!({"display_name":"SECRET"}));
    let file = a.home().join("profile.yaml");
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(dir.join("profile.yaml"), file).unwrap();
    assert!(!a.rows().to_string().contains("SECRET"));
    assert_eq!(a.owner.parses.get(), 0);
}
