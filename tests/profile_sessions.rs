use amateras_agent::{
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_routers::profiles::{ProfileSessions, ProfileStore},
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
        input_tokens INTEGER DEFAULT 2,output_tokens INTEGER DEFAULT 3,actual_cost_usd REAL,estimated_cost_usd REAL DEFAULT 0.25);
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
fn dbs() -> (Connection, Connection) {
    let a = create();
    let b = create();
    add(&a, "a", 100, "cli");
    add(&a, "b", 300, "telegram");
    add(&a, "c", 700, "cron");
    add(&b, "a", 600, "desktop");
    add(&b, "d", 500, "cron");
    add(&b, "e", 200, "discord");
    (a, b)
}
fn host<'a>(a: &'a Connection, b: &'a Connection) -> ProfileSessions<'a> {
    ProfileSessions {
        profiles: BTreeMap::from([
            ("default".into(), ProfileStore::Open(a)),
            ("work".into(), ProfileStore::Open(b)),
        ]),
        now: 850.,
    }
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
fn invoke(h: &ProfileSessions<'_>, suffix: &str, who: Option<&Principal>) -> Result<Value, u16> {
    let target = format!("/api/profiles/sessions{suffix}");
    let origin = "https://app.example";
    let request = Request {
        method: "GET",
        target: &target,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: None,
        principal: who,
    };
    App::new(origin, "", 4096, "webapp")
        .unwrap()
        .dispatch(request, &[][..], h)
}
fn get(h: &ProfileSessions<'_>, suffix: &str) -> Value {
    invoke(h, suffix, Some(&principal(None))).unwrap_or_else(|status| panic!("{suffix}: {status}"))
}
fn keys(v: &Value) -> Vec<String> {
    v["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{}/{}",
                row["profile"].as_str().unwrap(),
                row["id"].as_str().unwrap()
            )
        })
        .collect()
}
mod collection {
    use super::*;
    #[test]
    fn defaults() {
        let (a, b) = dbs();
        let d = get(&host(&a, &b), "");
        assert_eq!(d["profile_totals"], json!({"default":3,"work":3}));
        assert_eq!(d["total"], 6);
        assert_eq!(d["limit"], 20);
        assert_eq!(d["offset"], 0);
        assert_eq!(d["storage"], json!({}));
        assert_eq!(d["errors"], json!([]))
    }
    #[test]
    fn ordered() {
        let (a, b) = dbs();
        assert_eq!(
            keys(&get(&host(&a, &b), "")),
            [
                "default/c",
                "work/a",
                "work/d",
                "default/b",
                "work/e",
                "default/a"
            ]
        )
    }
    #[test]
    fn same_identifier() {
        let (a, b) = dbs();
        let d = get(&host(&a, &b), "?search=prompt+a");
        assert_eq!(keys(&d), ["work/a", "default/a"]);
        assert_eq!(d["sessions"][0]["is_default_profile"], false);
        assert_eq!(d["sessions"][1]["is_default_profile"], true)
    }
    #[test]
    fn single_profile() {
        let (a, b) = dbs();
        let d = get(&host(&a, &b), "?profile=work");
        assert_eq!(d["profile_totals"], json!({"work":3}));
        assert_eq!(keys(&d), ["work/a", "work/d", "work/e"])
    }
    #[test]
    fn unknown_profile() {
        let (a, b) = dbs();
        let d = get(&host(&a, &b), "?profile=absent");
        assert_eq!(d["sessions"], json!([]));
        assert_eq!(d["profile_totals"], json!({}))
    }
    #[test]
    fn page() {
        let (a, b) = dbs();
        let d = get(&host(&a, &b), "?offset=2&limit=2");
        assert_eq!(keys(&d), ["work/d", "default/b"]);
        assert_eq!(d["total"], 6)
    }
    #[test]
    fn zero_limit() {
        let (a, b) = dbs();
        let d = get(&host(&a, &b), "?limit=0");
        assert_eq!(d["sessions"], json!([]));
        assert_eq!(d["total"], 6)
    }
    #[test]
    fn very_large_offset() {
        let (a, b) = dbs();
        let d = get(&host(&a, &b), "?offset=9223372036854775807");
        assert_eq!(d["sessions"], json!([]));
        assert_eq!(d["total"], 6)
    }
    #[test]
    fn beyond_first_five_hundred() {
        let (a, b) = (create(), create());
        for i in 0..523 {
            add(&a, &i.to_string(), i, "cli")
        }
        let d = get(&host(&a, &b), "?offset=520&limit=10");
        assert_eq!(keys(&d), ["default/2", "default/1", "default/0"]);
        assert_eq!(d["total"], 523)
    }
    #[test]
    fn order() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET last_active=800 WHERE id='a'", [])
            .unwrap();
        assert_eq!(
            keys(&get(&host(&a, &b), "?order=created&limit=1")),
            ["default/c"]
        );
        assert_eq!(
            keys(&get(&host(&a, &b), "?order=recent&limit=1")),
            ["default/a"]
        )
    }
    #[test]
    fn pins_after_page() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET pinned=1 WHERE id='a'", [])
            .unwrap();
        assert_eq!(
            keys(&get(&host(&a, &b), "?limit=1")),
            ["default/c", "default/a"]
        )
    }
    #[test]
    fn pins_before_offset() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET pinned=1 WHERE id='c'", [])
            .unwrap();
        assert_eq!(keys(&get(&host(&a, &b), "?limit=1&offset=1")), ["work/a"])
    }
    #[test]
    fn archive() {
        let (a, b) = dbs();
        a.execute_batch(
            "UPDATE sessions SET pinned=1 WHERE id='a';UPDATE sessions SET archived=1 WHERE id='b'",
        )
        .unwrap();
        let d = get(&host(&a, &b), "?archived=only");
        assert_eq!(d["total"], 1);
        assert_eq!(keys(&d), ["default/b", "default/a"]);
        assert_eq!(
            keys(&get(&host(&a, &b), "?archived=only&search=prompt")),
            ["default/b"]
        )
    }
    #[test]
    fn hidden() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET hidden=1", []).unwrap();
        assert_eq!(get(&host(&a, &b), "")["total"], 3)
    }
    #[test]
    fn source() {
        let (a, b) = dbs();
        assert_eq!(
            keys(&get(&host(&a, &b), "?source=cron")),
            ["default/c", "work/d"]
        )
    }
    #[test]
    fn exclusions() {
        let (a, b) = dbs();
        assert_eq!(
            keys(&get(
                &host(&a, &b),
                "?sources=desktop,telegram,cron&exclude_sources=cron"
            )),
            ["work/a", "default/b"]
        )
    }
    #[test]
    fn compact() {
        let (a, b) = dbs();
        assert!(!get(&host(&a, &b), "").to_string().contains("secret"));
        assert_eq!(
            get(&host(&a, &b), "?full=1")["sessions"][0]["system_prompt"],
            "secret"
        )
    }
    #[test]
    fn cutoff() {
        let (a, b) = dbs();
        let d = get(&host(&a, &b), "?active_before=300");
        assert_eq!(keys(&d), ["work/e", "default/a"]);
        assert_eq!(d["total"], 2)
    }
    #[test]
    fn message_floor() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET row_count=4 WHERE id='a'", [])
            .unwrap();
        assert_eq!(keys(&get(&host(&a, &b), "?min_messages=2")), ["default/a"]);
        assert_eq!(get(&host(&a, &b), "?max_messages=1")["total"], 5)
    }
    #[test]
    fn search() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET title='İZMİR 調査' WHERE id='b'", [])
            .unwrap();
        let d = get(&host(&a, &b), "?search=+IZMIR+");
        assert_eq!(d["search"], "izmir");
        assert_eq!(keys(&d), ["default/b"]);
        assert_eq!(
            keys(&get(&host(&a, &b), "?search=%E8%AA%BF%E6%9F%BB")),
            ["default/b"]
        )
    }
    #[test]
    fn filtered_pins() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET pinned=1 WHERE id='a'", [])
            .unwrap();
        assert_eq!(
            keys(&get(&host(&a, &b), "?exclude_pinned=1&search=prompt+a")),
            ["work/a"]
        )
    }
    #[test]
    fn family_pin() {
        let (a, b) = dbs();
        a.execute_batch("UPDATE sessions SET pinned=1,hidden=1,parent_session_id='a' WHERE id='b'")
            .unwrap();
        assert_eq!(
            keys(&get(&host(&a, &b), "?profile=default&exclude_pinned=true")),
            ["default/c"]
        )
    }
    #[test]
    fn delegate_pin() {
        let (a, b) = dbs();
        a.execute_batch(
            "UPDATE sessions SET pinned=1,model_config='{\"_delegate_from\":\"a\"}' WHERE id='b'",
        )
        .unwrap();
        assert_eq!(
            keys(&get(&host(&a, &b), "?profile=default&exclude_pinned=1")),
            ["default/c"]
        )
    }
    #[test]
    fn family_cycle() {
        let (a, b) = dbs();
        a.execute_batch("UPDATE sessions SET pinned=1,parent_session_id='a' WHERE id='b';UPDATE sessions SET parent_session_id='b' WHERE id='a'").unwrap();
        assert_eq!(
            keys(&get(&host(&a, &b), "?profile=default&exclude_pinned=1")),
            ["default/c"]
        )
    }
}

mod sidebar {
    use super::*;
    #[test]
    fn slices() {
        let (a, b) = dbs();
        let v = get(&host(&a, &b), "/sidebar");
        assert_eq!(keys(&v["cron"]), ["default/c", "work/d"]);
        assert_eq!(keys(&v["recents"]).len(), 6);
        assert_eq!(v["messaging"]["total"], 6);
        assert_eq!(v["recents"]["profiles_truncated"]["work"], false)
    }
    #[test]
    fn limits() {
        let (a, b) = dbs();
        let v = get(
            &host(&a, &b),
            "/sidebar?recents_limit=1&cron_limit=1&messaging_limit=2",
        );
        assert_eq!(keys(&v["recents"]), ["default/c"]);
        assert_eq!(keys(&v["cron"]), ["default/c"]);
        assert_eq!(keys(&v["messaging"]), ["default/c", "work/a"]);
        assert_eq!(v["messaging"]["total"], 4);
        assert_eq!(
            v["recents"]["profiles_truncated"],
            json!({"default":true,"work":true})
        )
    }
    #[test]
    fn clamp() {
        let (a, b) = dbs();
        let v = get(
            &host(&a, &b),
            "/sidebar?recents_limit=-1&cron_limit=0&messaging_limit=0",
        );
        for k in ["recents", "cron", "messaging"] {
            assert_eq!(keys(&v[k]).len(), 1)
        }
    }
    #[test]
    fn source_lists() {
        let (a, b) = dbs();
        let v = get(
            &host(&a, &b),
            "/sidebar?recents_exclude=cron,desktop&messaging_exclude=cli,desktop,cron",
        );
        assert_eq!(keys(&v["recents"]), ["default/b", "work/e", "default/a"]);
        assert_eq!(keys(&v["messaging"]), ["default/b", "work/e"]);
        assert_eq!(keys(&v["cron"]), ["default/c", "work/d"])
    }
    #[test]
    fn scoped() {
        let (a, b) = dbs();
        let v = get(&host(&a, &b), "/sidebar?recents_profile=work");
        for k in ["recents", "cron", "messaging"] {
            assert!(keys(&v[k]).iter().all(|key| key.starts_with("work/")))
        }
        assert_eq!(v["recents"]["profiles_usage"].as_object().unwrap().len(), 1)
    }
    #[test]
    fn usage() {
        let (a, b) = dbs();
        let v = get(
            &host(&a, &b),
            "/sidebar?recents_limit=1&recents_exclude=cron",
        );
        assert_eq!(
            v["recents"]["profiles_usage"]["default"],
            json!({"tokens":15,"sessions":2,"cost_usd":0.75})
        )
    }
    #[test]
    fn actual() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET actual_cost_usd=1.0 WHERE id='a'", [])
            .unwrap();
        let v = get(&host(&a, &b), "/sidebar");
        assert_eq!(v["recents"]["profiles_usage"]["default"]["cost_usd"], 1.5)
    }
    #[test]
    fn no_archived() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET archived=1", []).unwrap();
        let v = get(&host(&a, &b), "/sidebar");
        assert_eq!(v["recents"]["profiles_usage"]["default"]["sessions"], 0);
        assert_eq!(keys(&v["cron"]), ["work/d"])
    }
    #[test]
    fn no_empty() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET row_count=0", []).unwrap();
        let v = get(&host(&a, &b), "/sidebar");
        assert_eq!(keys(&v["recents"]).len(), 3);
        assert_eq!(v["messaging"]["total"], 3)
    }
    #[test]
    fn old_pin() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET pinned=1 WHERE id='a'", [])
            .unwrap();
        let v = get(&host(&a, &b), "/sidebar?recents_limit=1");
        assert_eq!(keys(&v["recents"]), ["default/c", "default/a"]);
        assert_eq!(v["recents"]["sessions"][1]["preview"], "prompt a")
    }
    #[test]
    fn compact_only() {
        let (a, b) = dbs();
        assert!(!get(&host(&a, &b), "/sidebar?full=true")
            .to_string()
            .contains("secret"))
    }
    #[test]
    fn read_only() {
        let (a, b) = dbs();
        a.execute_batch("PRAGMA query_only=1").unwrap();
        b.execute_batch("PRAGMA query_only=1").unwrap();
        assert_eq!(get(&host(&a, &b), "/sidebar")["errors"], json!([]));
        assert!(a.is_autocommit() && b.is_autocommit())
    }
    #[test]
    fn profile_guard() {
        let (a, b) = dbs();
        a.execute("UPDATE sessions SET profile_name='work'", [])
            .unwrap();
        let v = get(&host(&a, &b), "/sidebar");
        assert_eq!(v["recents"]["profiles_usage"]["default"]["tokens"], 0);
        assert_eq!(v["recents"]["profiles_usage"]["default"]["cost_usd"], 0.)
    }
}
mod failures {
    use super::*;
    #[test]
    fn empty() {
        let h = ProfileSessions {
            profiles: BTreeMap::from([("new".into(), ProfileStore::Empty)]),
            now: 500.,
        };
        let v = get(&h, "/sidebar");
        assert_eq!(v["recents"]["sessions"], json!([]));
        assert_eq!(v["errors"], json!([]));
        assert_eq!(get(&h, "")["profile_totals"]["new"], 0)
    }
    #[test]
    fn unavailable() {
        let h = ProfileSessions {
            profiles: BTreeMap::from([("broken".into(), ProfileStore::Unavailable)]),
            now: 500.,
        };
        let v = get(&h, "/sidebar");
        for k in ["recents", "messaging", "cron"] {
            assert_eq!(v[k]["failed"], true);
            assert_eq!(v[k]["retry"], true);
            assert!(v[k].get("sessions").is_none());
            assert_eq!(v[k]["errors"][0]["profile"], "broken")
        }
    }
    #[test]
    fn partial() {
        let (a, b) = dbs();
        let mut h = host(&a, &b);
        h.profiles.insert("work".into(), ProfileStore::Unavailable);
        let v = get(&h, "/sidebar");
        assert_eq!(v["profiles_failed"]["work"]["retry"], true);
        assert_eq!(keys(&v["recents"]).len(), 3);
        assert_eq!(v["cron"]["profiles_failed"]["work"]["failed"], true);
        assert_eq!(v["messaging"]["errors"][0]["profile"], "work")
    }
    #[test]
    fn scoped_failure() {
        let (a, b) = dbs();
        let mut h = host(&a, &b);
        h.profiles.insert("work".into(), ProfileStore::Unavailable);
        let v = get(&h, "/sidebar?recents_profile=work");
        assert_eq!(v["recents"]["failed"], true);
        assert_eq!(
            get(&h, "/sidebar?recents_profile=default")["errors"],
            json!([])
        )
    }
    #[test]
    fn corrupt() {
        let h = ProfileSessions {
            profiles: BTreeMap::from([("broken".into(), ProfileStore::Corrupt)]),
            now: 500.,
        };
        for path in ["", "/sidebar"] {
            let v = get(&h, path);
            assert_eq!(v["storage"]["broken"], "corrupt");
            assert_eq!(v["errors"], json!([]))
        }
    }
    #[test]
    fn missing_schema() {
        let a = create();
        let b = Connection::open_in_memory().unwrap();
        let v = get(&host(&a, &b), "");
        assert_eq!(v["errors"][0]["profile"], "work");
        assert!(v["profile_totals"].get("work").is_none());
        assert!(!v.to_string().contains("no such table"));
        assert!(b.is_autocommit())
    }
    #[test]
    fn nested() {
        let (a, b) = dbs();
        b.execute_batch("BEGIN").unwrap();
        let v = get(&host(&a, &b), "/sidebar");
        assert_eq!(v["profiles_failed"]["work"]["failed"], true);
        assert!(!b.is_autocommit())
    }
}
mod scope {
    use super::*;
    #[test]
    fn anonymous() {
        let (a, b) = dbs();
        for path in ["", "/sidebar"] {
            assert_eq!(invoke(&host(&a, &b), path, None), Err(401))
        }
    }
    #[test]
    fn scoped_requires_selector() {
        let (a, b) = dbs();
        let p = principal(Some("work"));
        let h = host(&a, &b);
        for path in [
            "",
            "?profile=default",
            "?profile=all",
            "/sidebar",
            "/sidebar?profile=work",
            "/sidebar?recents_profile=default",
        ] {
            assert_eq!(invoke(&h, path, Some(&p)), Err(403), "{path}")
        }
    }
    #[test]
    fn scoped_ok() {
        let (a, b) = dbs();
        let p = principal(Some("work"));
        let h = host(&a, &b);
        assert_eq!(invoke(&h, "?profile=work", Some(&p)).unwrap()["total"], 3);
        assert_eq!(
            invoke(&h, "/sidebar?recents_profile=work", Some(&p)).unwrap()["messaging"]["total"],
            3
        )
    }
    #[test]
    fn invalid_request() {
        let (a, b) = dbs();
        let h = host(&a, &b);
        let p = principal(None);
        for path in [
            "?limit=501",
            "?limit=-1",
            "?offset=-1",
            "?active_before=NaN",
            "?max_messages=-1",
            "/sidebar?cron_limit=x",
        ] {
            assert_eq!(invoke(&h, path, Some(&p)), Err(422), "{path}")
        }
        for path in ["?order=invalid", "?archived=invalid"] {
            assert_eq!(invoke(&h, path, Some(&p)), Err(400))
        }
    }
}
