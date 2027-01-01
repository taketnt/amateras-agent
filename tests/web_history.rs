use amateras_agent::{
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_routers::sessions::SessionHistory,
        web_server_app::{App, Request},
    },
    persistence::sqlite::conversation::_store::sql_common,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

fn open() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,revision INTEGER DEFAULT 1,updated_at INTEGER,
        row_count INTEGER DEFAULT 0,archived INTEGER DEFAULT 0,pinned INTEGER DEFAULT 0,
        input_tokens INTEGER DEFAULT 2,output_tokens INTEGER DEFAULT 3,tool_call_count INTEGER DEFAULT 1);
        CREATE TABLE messages(session_id TEXT,body TEXT,seq INTEGER DEFAULT 0);").unwrap();
    sql_common::ensure_store_schema(&db).unwrap();
    db
}
fn add(db: &Connection, id: &str, t: i64) {
    db.execute(
        "INSERT INTO sessions(id,title,source,model,started_at) VALUES(?,?,'cli','test',?)",
        params![id, id, t],
    )
    .unwrap();
}
fn insert(db: &Connection, id: &str, body: Value) -> i64 {
    db.execute(
        "INSERT INTO messages(session_id,body) VALUES(?,?)",
        params![id, body.to_string()],
    )
    .unwrap();
    let key = db.last_insert_rowid();
    db.execute("UPDATE sessions SET row_count=row_count+1 WHERE id=?", [id])
        .unwrap();
    key
}
fn msg(db: &Connection, id: &str, role: &str, text: &str) -> i64 {
    insert(db, id, json!({"role":role,"timestamp":800,"content":text}))
}
fn fixture() -> Connection {
    let db = open();
    add(&db, "alpha", 100);
    add(&db, "beta", 200);
    add(&db, "gamma", 300);
    db.execute_batch("UPDATE sessions SET cwd='/repo/a',system_prompt='secret',model_config='{\"model\":\"test\"}' WHERE id='alpha';
        UPDATE sessions SET cwd='/repo/ab',source='desktop' WHERE id='beta';
        UPDATE sessions SET cwd='/repo/a/sub',archived=1,source='telegram' WHERE id='gamma';").unwrap();
    msg(&db, "alpha", "user", "first question");
    msg(&db, "alpha", "assistant", "first answer");
    msg(&db, "beta", "user", "other");
    msg(&db, "alpha", "user", "second question");
    msg(&db, "alpha", "assistant", "second answer");
    db
}
fn chain() -> Connection {
    let db = fixture();
    db.execute_batch("UPDATE sessions SET end_reason='compression',ended_at=700 WHERE id='alpha';
        UPDATE sessions SET parent_session_id='alpha',source='cli',started_at=850,title=NULL WHERE id='beta';").unwrap();
    db
}
fn invoke(db: &Connection, path: &str, p: Option<&Principal>) -> Result<Value, u16> {
    let origin = "https://app.example";
    let target = format!("/api/sessions{path}");
    let req = Request {
        method: "GET",
        target: &target,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: None,
        principal: p,
    };
    App::new(origin, "", 4096, "webapp").unwrap().dispatch(
        req,
        &[][..],
        &SessionHistory {
            db,
            profile: "work",
            now: 1000.,
        },
    )
}
fn principal() -> Principal {
    Principal {
        user: "alice".into(),
        source: Source::Session,
        provider: "local".into(),
        profile: None,
        local_owner: false,
    }
}
fn call(db: &Connection, path: &str) -> Result<Value, u16> {
    invoke(db, path, Some(&principal()))
}
fn get(db: &Connection, path: &str) -> Value {
    call(db, path).unwrap_or_else(|code| panic!("{path}: {code}"))
}
fn ids(db: &Connection, path: &str) -> Vec<String> {
    get(db, path)["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_owned())
        .collect()
}
fn message_ids(doc: &Value) -> Vec<i64> {
    doc["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_i64().unwrap())
        .collect()
}

mod listing {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(
            get(&open(), ""),
            json!({"sessions":[],"limit":20,"offset":0,"total":0,"storage":{}})
        )
    }
    #[test]
    fn defaults() {
        let doc = get(&fixture(), "");
        assert_eq!(doc["total"], 2);
        assert_eq!(doc["limit"], 20);
        assert_eq!(doc["offset"], 0)
    }
    #[test]
    fn created() {
        assert_eq!(ids(&fixture(), ""), ["beta", "alpha"])
    }
    #[test]
    fn recent() {
        let db = fixture();
        db.execute(
            "UPDATE sessions SET last_activity_at=950 WHERE id='alpha'",
            [],
        )
        .unwrap();
        assert_eq!(ids(&db, "?order=recent"), ["alpha", "beta"])
    }
    #[test]
    fn same_activity() {
        assert_eq!(ids(&fixture(), "?order=recent"), ["alpha", "beta"])
    }
    #[test]
    fn compact() {
        let doc = get(&fixture(), "");
        for k in ["model_config", "system_prompt", "secret", "origin_json"] {
            assert!(!doc.to_string().contains(k))
        }
    }
    #[test]
    fn full() {
        let doc = get(&fixture(), "?full=true");
        assert_eq!(doc["sessions"][1]["system_prompt"], "secret");
        assert_eq!(doc["sessions"][1]["model_config"]["model"], "test")
    }
    #[test]
    fn resolved_prompt() {
        let db = fixture();
        db.execute_batch("INSERT INTO system_prompts VALUES('h','resolved');UPDATE sessions SET system_prompt_hash='h'").unwrap();
        assert_eq!(
            get(&db, "?full=1")["sessions"][0]["system_prompt"],
            "resolved"
        )
    }
    #[test]
    fn malformed_config() {
        let db = fixture();
        db.execute("UPDATE sessions SET model_config='{'", [])
            .unwrap();
        assert!(get(&db, "?full=1")["sessions"][0]["model_config"].is_null())
    }
    #[test]
    fn pinned() {
        let db = fixture();
        db.execute("UPDATE sessions SET pinned=1 WHERE id='alpha'", [])
            .unwrap();
        assert_eq!(ids(&db, "?limit=1"), ["alpha", "beta"]);
        assert_eq!(ids(&db, "?limit=0"), ["alpha"]);
        assert_eq!(ids(&db, "?offset=1"), ["alpha"]);
        assert_eq!(get(&db, "?limit=0")["total"], 2)
    }
    #[test]
    fn pinned_order() {
        let db = fixture();
        db.execute("UPDATE sessions SET pinned=1", []).unwrap();
        assert_eq!(ids(&db, "?offset=99"), ["beta", "alpha"])
    }
    #[test]
    fn subagents() {
        let db = fixture();
        db.execute("UPDATE sessions SET source='subagent' WHERE id='beta'", [])
            .unwrap();
        assert_eq!(ids(&db, ""), ["alpha"]);
        assert_eq!(ids(&db, "?source=subagent"), ["beta"])
    }
    #[test]
    fn profile() {
        let db = fixture();
        db.execute(
            "UPDATE sessions SET profile_name='other' WHERE id='beta'",
            [],
        )
        .unwrap();
        assert_eq!(ids(&db, ""), ["alpha"]);
        assert_eq!(get(&db, "")["sessions"][0]["profile"], "work")
    }
    #[test]
    fn read_only() {
        let db = fixture();
        db.execute_batch("PRAGMA query_only=1").unwrap();
        for p in [
            "",
            "/stats",
            "/empty/count",
            "/alpha",
            "/alpha/timeline",
            "/alpha/export",
            "/alpha/mutation-snapshot",
            "/alpha/messages",
            "/search?q=alpha",
        ] {
            get(&db, p);
            assert!(db.is_autocommit());
        }
    }
    #[test]
    fn bounded() {
        let db = open();
        for n in 0..125 {
            add(&db, &n.to_string(), n)
        }
        assert_eq!(ids(&db, "").len(), 20);
        assert_eq!(ids(&db, "?limit=100").len(), 100);
        assert_eq!(ids(&db, "?limit=100&offset=120").len(), 5);
        assert_eq!(get(&db, "?limit=0")["total"], 125)
    }
    #[test]
    fn visibility() {
        let db = fixture();
        db.execute_batch("UPDATE sessions SET hidden=1 WHERE id='alpha';UPDATE sessions SET archived=2 WHERE id='beta';").unwrap();
        assert_eq!(ids(&db, "?archived=include"), ["gamma"])
    }
    #[test]
    fn archive() {
        assert_eq!(ids(&fixture(), "?archived=only"), ["gamma"])
    }
    #[test]
    fn include() {
        assert_eq!(
            ids(&fixture(), "?archived=include"),
            ["gamma", "beta", "alpha"]
        )
    }
    #[test]
    fn exclude() {
        assert_eq!(ids(&fixture(), "?archived=exclude"), ["beta", "alpha"])
    }
    #[test]
    fn first_page() {
        assert_eq!(ids(&fixture(), "?limit=1"), ["beta"])
    }
    #[test]
    fn second_page() {
        assert_eq!(ids(&fixture(), "?limit=1&offset=1"), ["alpha"])
    }
    #[test]
    fn single_source() {
        assert_eq!(ids(&fixture(), "?source=cli"), ["alpha"])
    }
    #[test]
    fn multiple_sources() {
        assert_eq!(
            ids(&fixture(), "?sources=desktop%2C+cli"),
            ["beta", "alpha"]
        )
    }
    #[test]
    fn source_override() {
        assert_eq!(ids(&fixture(), "?source=cli&sources=desktop"), ["alpha"])
    }
    #[test]
    fn exclude_source() {
        assert_eq!(ids(&fixture(), "?exclude_sources=cli"), ["beta"])
    }
    #[test]
    fn exclusion_wins() {
        assert_eq!(
            ids(&fixture(), "?source=cli&exclude_sources=cli"),
            Vec::<String>::new()
        )
    }
    #[test]
    fn prefix() {
        assert_eq!(
            ids(&fixture(), "?cwd_prefix=%2Frepo%2Fa&archived=include"),
            ["gamma", "alpha"]
        )
    }
    #[test]
    fn directory_slash() {
        assert_eq!(ids(&fixture(), "?cwd_prefix=%2Frepo%2Fa%2F"), ["alpha"])
    }
    #[test]
    fn minimum() {
        assert_eq!(ids(&fixture(), "?min_messages=2"), ["alpha"])
    }
    #[test]
    fn exact_minimum() {
        assert_eq!(ids(&fixture(), "?min_messages=4"), ["alpha"])
    }
    #[test]
    fn negative_minimum() {
        assert_eq!(ids(&fixture(), "?min_messages=-1"), ["beta", "alpha"])
    }
    #[test]
    fn no_matches() {
        assert_eq!(ids(&fixture(), "?min_messages=5"), Vec::<String>::new())
    }
    #[test]
    fn empty_page() {
        assert_eq!(ids(&fixture(), "?limit=0"), Vec::<String>::new())
    }
    #[test]
    fn huge_offset() {
        assert_eq!(
            ids(&fixture(), "?offset=9223372036854775807"),
            Vec::<String>::new()
        )
    }
    #[test]
    fn absent_source() {
        assert_eq!(ids(&fixture(), "?source=cron"), Vec::<String>::new())
    }
    #[test]
    fn current() {
        assert_eq!(ids(&fixture(), "?profile=current"), ["beta", "alpha"])
    }
    #[test]
    fn own() {
        assert_eq!(ids(&fixture(), "?profile=work"), ["beta", "alpha"])
    }
}
mod detail {
    use super::*;
    #[test]
    fn full_id() {
        let v = get(&fixture(), "/alpha");
        assert_eq!(v["id"], "alpha");
        assert_eq!(v["profile"], "work");
        assert_eq!(v["is_default_profile"], false);
        assert_eq!(v["preview"], "first question");
        assert_eq!(v["message_count"], 4);
        assert_eq!(v["model"], "test")
    }
    #[test]
    fn active() {
        assert_eq!(get(&fixture(), "/alpha")["is_active"], true)
    }
    #[test]
    fn inactive() {
        assert_eq!(get(&fixture(), "/gamma")["is_active"], false)
    }
    #[test]
    fn threshold() {
        let db = fixture();
        db.execute("UPDATE sessions SET last_active=700 WHERE id='gamma'", [])
            .unwrap();
        assert_eq!(get(&db, "/gamma")["is_active"], false)
    }
    #[test]
    fn expired_turn() {
        let db = fixture();
        db.execute("UPDATE sessions SET turn_started_at=290", [])
            .unwrap();
        assert_eq!(get(&db, "/alpha")["turn_started_at"], 290.0);
        assert!(get(&db, "/gamma")["turn_started_at"].is_null())
    }
    #[test]
    fn ended_turn() {
        assert_eq!(get(&chain(), "/alpha")["is_active"], false)
    }
    #[test]
    fn archive_flag() {
        let v = get(&fixture(), "/gamma");
        assert_eq!(v["archived"], true);
        assert_eq!(v["pinned"], false)
    }
    #[test]
    fn usage() {
        let v = get(&fixture(), "/alpha");
        assert_eq!(v["input_tokens"], 2);
        assert_eq!(v["output_tokens"], 3);
        assert_eq!(v["tool_call_count"], 1)
    }
    #[test]
    fn prefix() {
        assert_eq!(get(&fixture(), "/alp")["id"], "alpha")
    }
    #[test]
    fn ambiguous() {
        let db = fixture();
        add(&db, "alpaca", 0);
        assert_eq!(call(&db, "/alp"), Err(404))
    }
    #[test]
    fn exact_wins() {
        let db = fixture();
        add(&db, "alp", 0);
        assert_eq!(get(&db, "/alp")["id"], "alp")
    }
    #[test]
    fn literal_underscore() {
        let db = fixture();
        add(&db, "a_b", 0);
        assert_eq!(get(&db, "/a_")["id"], "a_b")
    }
    #[test]
    fn no_prompt() {
        assert!(!get(&fixture(), "/alpha").to_string().contains("secret"))
    }
    #[test]
    fn no_preview() {
        assert!(get(&fixture(), "/gamma")["preview"].is_null())
    }
    #[test]
    fn preview_kind() {
        let db = open();
        add(&db, "q", 1);
        insert(
            &db,
            "q",
            json!({"role":"user","display_kind":"hidden","content":"secret"}),
        );
        msg(&db, "q", "assistant", "ignore");
        msg(&db, "q", "user", "  visible  text  ");
        assert_eq!(get(&db, "/q")["preview"], "visible text")
    }
    #[test]
    fn preview_length() {
        let db = open();
        add(&db, "q", 1);
        msg(&db, "q", "user", &"語".repeat(140));
        let v = get(&db, "/q");
        let t = v["preview"].as_str().unwrap();
        assert_eq!(t.chars().count(), 120);
        assert!(t.ends_with('…'))
    }
}

mod counts {
    use super::*;
    #[test]
    fn no_sessions() {
        assert_eq!(
            get(&open(), "/stats"),
            json!({"total":0,"active_store":0,"archived":0,"messages":0,"by_source":{}})
        )
    }
    #[test]
    fn counts() {
        assert_eq!(
            get(&fixture(), "/stats"),
            json!({"total":3,"active_store":2,"archived":1,"messages":5,
            "by_source":{"cli":1,"desktop":1,"telegram":1}})
        )
    }
    #[test]
    fn compressed() {
        let d = get(&chain(), "/stats");
        assert_eq!(d["total"], 2);
        assert_eq!(d["messages"], 5);
        assert_eq!(d["by_source"]["cli"], 1)
    }
    #[test]
    fn other_profile() {
        let db = fixture();
        db.execute(
            "UPDATE sessions SET profile_name='other' WHERE id='alpha'",
            [],
        )
        .unwrap();
        let d = get(&db, "/stats");
        assert_eq!(d["total"], 2);
        assert_eq!(d["messages"], 1);
        assert!(d["by_source"].get("cli").is_none())
    }
    #[test]
    fn deleted() {
        let db = fixture();
        db.execute("UPDATE sessions SET archived=2 WHERE id='alpha'", [])
            .unwrap();
        let d = get(&db, "/stats");
        assert_eq!(d["total"], 2);
        assert_eq!(d["messages"], 1)
    }
    #[test]
    fn orphan() {
        let db = open();
        msg(&db, "missing", "user", "lost");
        assert_eq!(get(&db, "/stats")["messages"], 0)
    }
    #[test]
    fn messages_are_counted() {
        let db = fixture();
        db.execute("UPDATE sessions SET row_count=0", []).unwrap();
        assert_eq!(get(&db, "/stats")["messages"], 5)
    }
    fn sweep(columns: &str) -> i64 {
        let db = open();
        add(&db, "x", 10);
        db.execute_batch(&format!("UPDATE sessions SET ended_at=20{columns}"))
            .unwrap();
        get(&db, "/empty/count")["count"].as_i64().unwrap()
    }
    #[test]
    fn empty_ended() {
        assert_eq!(sweep(""), 1)
    }
    #[test]
    fn empty_live() {
        let db = open();
        add(&db, "x", 1);
        assert_eq!(get(&db, "/empty/count")["count"], 0)
    }
    #[test]
    fn empty_pinned() {
        assert_eq!(sweep(",pinned=1"), 0)
    }
    #[test]
    fn empty_archived() {
        assert_eq!(sweep(",archived=1"), 0)
    }
    #[test]
    fn empty_hidden() {
        assert_eq!(sweep(",hidden=1"), 0)
    }
    #[test]
    fn empty_other() {
        assert_eq!(sweep(",profile_name='other'"), 0)
    }
    #[test]
    fn empty_voice() {
        assert_eq!(sweep(",model_config='{\"_voice_chat\":true}'"), 0)
    }
    #[test]
    fn nonvoice() {
        assert_eq!(sweep(",model_config='{\"_voice_chat\":false}'"), 1)
    }
    #[test]
    fn malformed_model() {
        assert_eq!(sweep(",model_config='{'"), 1)
    }
    #[test]
    fn stale_count() {
        let db = fixture();
        db.execute("UPDATE sessions SET row_count=0,ended_at=900", [])
            .unwrap();
        assert_eq!(get(&db, "/empty/count")["count"], 0)
    }
}
mod snapshots {
    use super::*;
    #[test]
    fn missing() {
        assert_eq!(
            get(&open(), "/a/mutation-snapshot"),
            json!({"session_id":"a","exists":false,"runtime_revision":0,
            "runtime_generation":null,"project_id":null})
        )
    }
    #[test]
    fn exact() {
        let db = fixture();
        assert_eq!(get(&db, "/alp/mutation-snapshot")["exists"], false);
        assert_eq!(get(&db, "/alpha/mutation-snapshot")["exists"], true)
    }
    #[test]
    fn generation() {
        let db = fixture();
        db.execute(
            "UPDATE sessions SET runtime_revision=8,runtime_generation=4",
            [],
        )
        .unwrap();
        let v = get(&db, "/alpha/mutation-snapshot");
        assert_eq!(v["runtime_revision"], 8);
        assert_eq!(v["runtime_generation"], 4)
    }
    #[test]
    fn project() {
        let db = fixture();
        db.execute_batch(
            "ALTER TABLE sessions ADD COLUMN project_id TEXT;UPDATE sessions SET project_id='p'",
        )
        .unwrap();
        assert_eq!(get(&db, "/alpha/mutation-snapshot")["project_id"], "p")
    }
    #[test]
    fn no_write() {
        let db = open();
        get(&db, "/absent/mutation-snapshot");
        assert_eq!(get(&db, "/stats")["total"], 0)
    }
}
mod lineage {
    use super::*;
    #[test]
    fn leaf() {
        assert_eq!(
            get(&fixture(), "/alp/latest-descendant"),
            json!({"requested_session_id":"alpha","session_id":"alpha","path":["alpha"],"changed":false})
        )
    }
    #[test]
    fn child() {
        assert_eq!(
            get(&chain(), "/alpha/latest-descendant"),
            json!({"requested_session_id":"alpha","session_id":"beta","path":["alpha","beta"],"changed":true})
        )
    }
    #[test]
    fn newest() {
        let db = chain();
        add(&db, "delta", 900);
        db.execute(
            "UPDATE sessions SET parent_session_id='alpha' WHERE id='delta'",
            [],
        )
        .unwrap();
        assert_eq!(get(&db, "/alpha/latest-descendant")["session_id"], "delta");
        assert_eq!(ids(&db, ""), ["delta"])
    }
    #[test]
    fn older_title() {
        let db = chain();
        let v = get(&db, "");
        assert_eq!(v["total"], 1);
        assert_eq!(v["sessions"][0]["id"], "beta");
        assert_eq!(v["sessions"][0]["title"], "alpha");
        assert_eq!(v["sessions"][0]["continuation_kind"], "compression")
    }
    #[test]
    fn newer_title() {
        let db = chain();
        db.execute("UPDATE sessions SET title='recent' WHERE id='beta'", [])
            .unwrap();
        assert_eq!(get(&db, "")["sessions"][0]["title"], "recent")
    }
    #[test]
    fn combined_floor() {
        let db = chain();
        assert_eq!(ids(&db, "?min_messages=5"), ["beta"]);
        assert!(ids(&db, "?min_messages=6").is_empty())
    }
    #[test]
    fn parent_activity() {
        let db = chain();
        db.execute(
            "UPDATE sessions SET last_activity_at=999 WHERE id='alpha'",
            [],
        )
        .unwrap();
        assert_eq!(get(&db, "")["sessions"][0]["last_active"], 999.)
    }
    #[test]
    fn parent_pin() {
        let db = chain();
        db.execute("UPDATE sessions SET pinned=1 WHERE id='alpha'", [])
            .unwrap();
        assert_eq!(ids(&db, "?limit=0"), ["beta"])
    }
    #[test]
    fn continuation_detail() {
        let db = chain();
        assert_eq!(get(&db, "/beta")["continuation_kind"], "compression");
        assert_eq!(get(&db, "/alpha")["id"], "alpha")
    }
    #[test]
    fn fork_markers() {
        for marker in [
            "_branched_from",
            "_delegate_from",
            "_reset_from",
            "_forked_from",
        ] {
            let db = chain();
            db.execute(
                "UPDATE sessions SET model_config=? WHERE id='beta'",
                [json!({(marker):"alpha"}).to_string()],
            )
            .unwrap();
            assert_eq!(get(&db, "/alpha/latest-descendant")["changed"], false);
            assert_eq!(ids(&db, "").len(), 2);
            assert_eq!(get(&db, "/stats")["total"], 3)
        }
    }
    #[test]
    fn tool_child() {
        let db = chain();
        db.execute("UPDATE sessions SET source='tool' WHERE id='beta'", [])
            .unwrap();
        assert_eq!(get(&db, "/alpha/latest-descendant")["changed"], false)
    }
    #[test]
    fn delegated() {
        let db = chain();
        db.execute(
            "UPDATE sessions SET created_source='subagent' WHERE id='beta'",
            [],
        )
        .unwrap();
        assert_eq!(get(&db, "/alpha/latest-descendant")["changed"], false)
    }
    #[test]
    fn different_owner() {
        let db = chain();
        db.execute(
            "UPDATE sessions SET profile_name='elsewhere' WHERE id='beta'",
            [],
        )
        .unwrap();
        assert_eq!(get(&db, "/alpha/latest-descendant")["changed"], false);
        assert_eq!(ids(&db, ""), ["alpha"])
    }
    #[test]
    fn growing() {
        let db = chain();
        add(&db, "next", 930);
        db.execute_batch("UPDATE sessions SET end_reason='compression' WHERE id='beta';UPDATE sessions SET parent_session_id='beta',title=NULL WHERE id='next'").unwrap();
        assert_eq!(
            get(&db, "/alpha/latest-descendant")["path"],
            json!(["alpha", "beta", "next"])
        );
        assert_eq!(
            get(&db, "/beta/latest-descendant")["path"],
            json!(["beta", "next"])
        );
        assert_eq!(ids(&db, ""), ["next"])
    }
    #[test]
    fn cycle_terminates() {
        let db = chain();
        db.execute_batch("UPDATE sessions SET end_reason='compression' WHERE id='beta';UPDATE sessions SET parent_session_id='beta' WHERE id='alpha'").unwrap();
        assert_eq!(
            get(&db, "/alpha/latest-descendant")["path"],
            json!(["alpha", "beta"])
        )
    }
    #[test]
    fn unlinked_parent() {
        let db = chain();
        db.execute(
            "UPDATE sessions SET end_reason='reset' WHERE id='alpha'",
            [],
        )
        .unwrap();
        assert_eq!(ids(&db, ""), ["beta", "alpha"]);
        assert_eq!(get(&db, "/alpha/latest-descendant")["changed"], false)
    }
}

mod transcript {
    use super::*;
    #[test]
    fn default_page() {
        let v = get(&fixture(), "/alpha/messages");
        assert_eq!(message_ids(&v), [1, 2, 4, 5]);
        assert_eq!(v["session_id"], "alpha");
        assert_eq!(v["profile"], "work");
        assert_eq!(
            v["pagination"],
            json!({"limit":500,"order":"latest","offset":0,"returned":4,"has_more":false,"next_cursor":null})
        )
    }
    #[test]
    fn explicit() {
        let v = get(&fixture(), "/alpha/messages?limit=2");
        assert_eq!(message_ids(&v), [1, 2]);
        assert_eq!(
            v["pagination"],
            json!({"limit":2,"order":"oldest","offset":0,"returned":2})
        )
    }
    #[test]
    fn newest() {
        assert_eq!(
            message_ids(&get(&fixture(), "/alpha/messages?limit=2&order=latest")),
            [4, 5]
        )
    }
    #[test]
    fn offset() {
        assert_eq!(
            message_ids(&get(&fixture(), "/alpha/messages?limit=2&offset=1")),
            [2, 4]
        )
    }
    #[test]
    fn empty_page() {
        assert_eq!(
            get(&fixture(), "/alpha/messages?limit=0")["messages"],
            json!([])
        )
    }
    #[test]
    fn no_messages() {
        assert_eq!(
            get(&fixture(), "/gamma/messages")["pagination"]["returned"],
            0
        )
    }
    #[test]
    fn capped() {
        assert_eq!(
            get(&fixture(), "/alpha/messages?limit=10000")["pagination"]["limit"],
            500
        )
    }
    #[test]
    fn prefix() {
        assert_eq!(get(&fixture(), "/alp/messages")["session_id"], "alpha")
    }
    #[test]
    fn single() {
        let v = get(&fixture(), "/alpha/messages/2");
        assert_eq!(v["message"]["content"], "first answer");
        assert_eq!(v["message"]["id"], 2);
        assert_eq!(v["profile"], "work")
    }
    #[test]
    fn row_belongs_to_session() {
        assert_eq!(call(&fixture(), "/alpha/messages/3"), Err(404))
    }
    #[test]
    fn cursor() {
        let db = fixture();
        let first = get(&db, "/alpha/messages?order=latest&limit=2");
        assert_eq!(first["pagination"]["has_more"], true);
        let c = first["pagination"]["next_cursor"].as_str().unwrap();
        msg(&db, "alpha", "user", "appended");
        let v = get(&db, &format!("/alpha/messages?before_cursor={c}"));
        assert_eq!(message_ids(&v), [1, 2]);
        assert_eq!(v["pagination"]["has_more"], false)
    }
    #[test]
    fn cursor_mismatch() {
        let db = fixture();
        let v = get(&db, "/alpha/messages?order=latest&limit=1");
        let c = v["pagination"]["next_cursor"].as_str().unwrap();
        for path in [
            "/beta/messages?",
            "/alpha/messages?include_compacted=true&",
            "/alpha/messages?offset=1&",
            "/alpha/messages?order=oldest&",
        ] {
            assert_eq!(call(&db, &format!("{path}before_cursor={c}")), Err(400))
        }
    }
    #[test]
    fn compression() {
        let db = chain();
        let v = get(&db, "/beta/messages?include_compacted=true");
        assert!(message_ids(&v).contains(&1));
        assert!(message_ids(&v).contains(&3));
        assert_eq!(
            get(&db, "/beta/messages/1")["message"]["content"],
            "first question"
        )
    }
    #[test]
    fn no_future() {
        let db = chain();
        assert_eq!(call(&db, "/alpha/messages/3"), Err(404))
    }
    #[test]
    fn inactive() {
        let db = fixture();
        insert(
            &db,
            "alpha",
            json!({"role":"user","content":"archived","active":false,"compacted":true}),
        );
        assert_eq!(message_ids(&get(&db, "/alpha/messages")), [1, 2, 4, 5]);
        assert!(message_ids(&get(&db, "/alpha/messages?include_compacted=1")).contains(&6))
    }
    #[test]
    fn model_only() {
        let db = fixture();
        insert(
            &db,
            "alpha",
            json!({"role":"assistant","content":"private","display_metadata":{"model_only":true}}),
        );
        for path in [
            "/alpha/messages",
            "/alpha/messages?include_compacted=true",
            "/alpha/messages/around?row_id=1",
            "/alpha/export",
        ] {
            assert!(!get(&db, path).to_string().contains("private"))
        }
        assert_eq!(call(&db, "/alpha/messages/6"), Err(404))
    }
    #[test]
    fn hidden() {
        let db = fixture();
        insert(
            &db,
            "alpha",
            json!({"role":"user","content":"secret","display_kind":"hidden"}),
        );
        let v = get(&db, "/alpha/messages");
        assert_eq!(v["pagination"]["returned"], 4);
        assert_eq!(message_ids(&v), [1, 2, 4, 5]);
        assert_eq!(call(&db, "/alpha/messages/6"), Err(404))
    }
    #[test]
    fn projection() {
        let db = fixture();
        insert(
            &db,
            "alpha",
            json!({"role":"user","content":"visible","api_content":"private","other":"private","session_id":"spoof"}),
        );
        let v = get(&db, "/alpha/messages");
        assert!(!v.to_string().contains("private"));
        assert_eq!(v["messages"][4]["session_id"], "alpha")
    }
    #[test]
    fn inline_off() {
        let db = open();
        add(&db, "s", 10);
        insert(
            &db,
            "s",
            json!({"role":"user","content":[{"type":"text","text":"説明"},{"type":"image_url","image_url":{"url":"data:image/png;base64,hidden"}}]}),
        );
        assert_eq!(
            get(&db, "/s/messages?inline_images=false")["messages"][0]["content"],
            "説明"
        );
        assert_eq!(
            get(&db, "/s/messages/1?inline_images=false")["message"]["content"],
            "説明"
        );
        assert!(get(&db, "/s/messages")["messages"][0]["content"].is_array())
    }
    #[test]
    fn tool_preview() {
        let db = fixture();
        insert(
            &db,
            "alpha",
            json!({"role":"tool","tool_name":"read_file","content":"日本語の長い出力"}),
        );
        for path in [
            "/alpha/messages?tool_preview_chars=3",
            "/alpha/messages/around?row_id=1&tool_preview_chars=3",
        ] {
            let v = get(&db, path);
            let row = &v["messages"][4];
            assert_eq!(row["content_truncated"], true);
            assert_eq!(row["content_chars"], 8);
            assert_eq!(row["content_bytes"], 24)
        }
        assert_eq!(
            get(&db, "/alpha/messages/6")["message"]["content"],
            "日本語の長い出力"
        )
    }
}
mod prompts {
    use super::*;
    #[test]
    fn timeline() {
        let v = get(&fixture(), "/alpha/timeline");
        assert_eq!(v["entries"].as_array().unwrap().len(), 2);
        assert_eq!(v["entries"][0]["row_id"], 1);
        assert_eq!(v["entries"][1]["preview"], "second question");
        assert_eq!(v["entries"][1]["row_id"], 4);
        assert_eq!(v["profile"], "work");
        assert_eq!(v["pagination"]["total"], 2)
    }
    #[test]
    fn first() {
        let v = get(&fixture(), "/alpha/timeline?limit=1");
        assert_eq!(
            v["pagination"],
            json!({"limit":1,"after_row_id":0,"returned":1,"total":2,"has_more":true,"next_cursor":1})
        )
    }
    #[test]
    fn second() {
        let v = get(&fixture(), "/alpha/timeline?limit=1&after_row_id=1");
        assert_eq!(v["entries"][0]["row_id"], 4);
        assert_eq!(v["pagination"]["has_more"], false);
        assert!(v["pagination"]["next_cursor"].is_null())
    }
    #[test]
    fn last() {
        assert_eq!(
            get(&fixture(), "/alpha/timeline?after_row_id=4")["entries"],
            json!([])
        )
    }
    #[test]
    fn unknown_cursor() {
        assert_eq!(
            get(&fixture(), "/alpha/timeline?after_row_id=3")["entries"][0]["row_id"],
            1
        )
    }
    #[test]
    fn empty() {
        assert_eq!(get(&fixture(), "/gamma/timeline")["pagination"]["total"], 0)
    }
    #[test]
    fn ancestor() {
        let v = get(&chain(), "/beta/timeline");
        assert_eq!(v["pagination"]["total"], 3);
        assert_eq!(v["entries"][0]["row_id"], 1)
    }
    #[test]
    fn filtered() {
        let db = fixture();
        for text in [
            "[CONTEXT SUMMARY] hidden",
            "[ASYNC COMPLETE] done",
            " [STILL IN PROGRESS] pending",
            "   ",
        ] {
            msg(&db, "alpha", "user", text);
        }
        assert_eq!(get(&db, "/alpha/timeline")["pagination"]["total"], 2)
    }
    #[test]
    fn around() {
        let v = get(&fixture(), "/alpha/messages/around?row_id=4&limit=1");
        assert_eq!(message_ids(&v), [4]);
        assert_eq!(
            v["pagination"],
            json!({"row_id":4,"limit":1,"returned":1,"order":"oldest","offset":2,"total":4,"has_older":true,"has_newer":true})
        )
    }
    #[test]
    fn first_around() {
        let v = get(&fixture(), "/alpha/messages/around?row_id=1");
        assert_eq!(message_ids(&v), [1, 2, 4, 5]);
        assert_eq!(v["pagination"]["has_older"], false);
        assert_eq!(v["pagination"]["has_newer"], false)
    }
    #[test]
    fn single_around() {
        assert_eq!(
            message_ids(&get(&fixture(), "/beta/messages/around?row_id=3")),
            [3]
        )
    }
    #[test]
    fn around_parent() {
        assert_eq!(
            get(&chain(), "/beta/messages/around?row_id=1")["messages"][0]["content"],
            "first question"
        )
    }
}
mod export {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(get(&fixture(), "/gamma/export")["messages"], json!([]))
    }
    #[test]
    fn metadata() {
        let v = get(&fixture(), "/alpha/export");
        assert_eq!(v["title"], "alpha");
        assert_eq!(v["profile"], "work");
        assert!(!v.to_string().contains("secret"));
        assert_eq!(message_ids(&v), [1, 2, 4, 5])
    }
    #[test]
    fn segment() {
        assert_eq!(message_ids(&get(&chain(), "/beta/export")), [3])
    }
    #[test]
    fn flags() {
        let db = fixture();
        insert(
            &db,
            "alpha",
            json!({"role":"user","content":"previous","active":false,"compacted":true}),
        );
        let v = get(&db, "/alpha/export");
        let row = &v["messages"][4];
        assert_eq!(row["active"], false);
        assert_eq!(row["compacted"], true)
    }
    #[test]
    fn several_pages() {
        let db = open();
        add(&db, "a", 0);
        add(&db, "b", 0);
        for i in 0..501 {
            msg(&db, "a", "user", &i.to_string());
            msg(&db, "b", "user", "foreign");
        }
        let v = get(&db, "/a/export");
        let rows = v["messages"].as_array().unwrap();
        assert_eq!(rows.len(), 501);
        assert_eq!(rows[500]["id"], 1001);
        assert_eq!(rows[500]["content"], "500");
        assert!(!v.to_string().contains("foreign"))
    }
}

mod boundary {
    use super::*;
    #[test]
    fn limit() {
        assert_eq!(call(&fixture(), "?limit=101"), Err(422))
    }
    #[test]
    fn negative() {
        assert_eq!(call(&fixture(), "?limit=-1"), Err(422))
    }
    #[test]
    fn offset() {
        assert_eq!(call(&fixture(), "?offset=-1"), Err(422))
    }
    #[test]
    fn order() {
        assert_eq!(call(&fixture(), "?order=unknown"), Err(400))
    }
    #[test]
    fn archive() {
        assert_eq!(call(&fixture(), "?archived=all"), Err(400))
    }
    #[test]
    fn bad_flag() {
        assert_eq!(call(&fixture(), "?full=notabool"), Err(422))
    }
    #[test]
    fn profile() {
        assert_eq!(call(&fixture(), "?profile=default"), Err(403))
    }
    #[test]
    fn stats_profile() {
        assert_eq!(call(&fixture(), "/stats?profile=other"), Err(403))
    }
    #[test]
    fn detail_profile() {
        assert_eq!(call(&fixture(), "/alpha?profile=other"), Err(403))
    }
    #[test]
    fn missing() {
        assert_eq!(call(&fixture(), "/missing"), Err(404))
    }
    #[test]
    fn missing_export() {
        assert_eq!(call(&fixture(), "/missing/export"), Err(404))
    }
    #[test]
    fn missing_latest() {
        assert_eq!(call(&fixture(), "/missing/latest-descendant"), Err(404))
    }
    #[test]
    fn missing_page() {
        assert_eq!(call(&fixture(), "/missing/messages"), Err(404))
    }
    #[test]
    fn prefix_timeline() {
        assert_eq!(call(&fixture(), "/alp/timeline"), Err(404))
    }
    #[test]
    fn prefix_around() {
        assert_eq!(call(&fixture(), "/alp/messages/around?row_id=1"), Err(404))
    }
    #[test]
    fn after() {
        assert_eq!(
            call(&fixture(), "/alpha/timeline?after_row_id=-1"),
            Err(422)
        )
    }
    #[test]
    fn timeline_min() {
        assert_eq!(call(&fixture(), "/alpha/timeline?limit=0"), Err(422))
    }
    #[test]
    fn timeline_max() {
        assert_eq!(call(&fixture(), "/alpha/timeline?limit=501"), Err(422))
    }
    #[test]
    fn no_anchor() {
        assert_eq!(call(&fixture(), "/alpha/messages/around"), Err(422))
    }
    #[test]
    fn zero_anchor() {
        assert_eq!(
            call(&fixture(), "/alpha/messages/around?row_id=0"),
            Err(422)
        )
    }
    #[test]
    fn negative_anchor() {
        assert_eq!(
            call(&fixture(), "/alpha/messages/around?row_id=-1"),
            Err(422)
        )
    }
    #[test]
    fn huge_window() {
        assert_eq!(
            call(&fixture(), "/alpha/messages/around?row_id=1&limit=121"),
            Err(422)
        )
    }
    #[test]
    fn no_window() {
        assert_eq!(
            call(&fixture(), "/alpha/messages/around?row_id=1&limit=0"),
            Err(422)
        )
    }
    #[test]
    fn foreign_anchor() {
        assert_eq!(
            call(&fixture(), "/alpha/messages/around?row_id=3"),
            Err(404)
        )
    }
    #[test]
    fn assistant() {
        assert_eq!(
            call(&fixture(), "/alpha/messages/around?row_id=2"),
            Err(404)
        )
    }
    #[test]
    fn missing_anchor() {
        assert_eq!(
            call(&fixture(), "/alpha/messages/around?row_id=200"),
            Err(404)
        )
    }
    #[test]
    fn invalid_order() {
        assert_eq!(call(&fixture(), "/alpha/messages?order=forward"), Err(400))
    }
    #[test]
    fn negative_page() {
        assert_eq!(call(&fixture(), "/alpha/messages?limit=-1"), Err(422))
    }
    #[test]
    fn negative_offset() {
        assert_eq!(call(&fixture(), "/alpha/messages?offset=-1"), Err(422))
    }
    #[test]
    fn invalid_preview() {
        assert_eq!(
            call(&fixture(), "/alpha/messages?tool_preview_chars=0"),
            Err(422)
        )
    }
    #[test]
    fn oversized_preview() {
        assert_eq!(
            call(
                &fixture(),
                "/alpha/messages/around?row_id=1&tool_preview_chars=65537"
            ),
            Err(422)
        )
    }
    #[test]
    fn invalid_cursor() {
        assert_eq!(
            call(&fixture(), "/alpha/messages?before_cursor=no"),
            Err(400)
        )
    }
    #[test]
    fn invalid_message() {
        assert_eq!(call(&fixture(), "/alpha/messages/0"), Err(404))
    }
    #[test]
    fn missing_message() {
        assert_eq!(call(&fixture(), "/alpha/messages/50000"), Err(404))
    }
    #[test]
    fn non_numeric() {
        assert_eq!(call(&fixture(), "/alpha/messages/no"), Err(422))
    }
    #[test]
    fn bad_inline() {
        assert_eq!(
            call(&fixture(), "/alpha/messages?inline_images=unknown"),
            Err(422)
        )
    }
    #[test]
    fn unauthenticated() {
        for path in ["", "/stats", "/alpha/export", "/alpha/timeline"] {
            assert_eq!(invoke(&fixture(), path, None), Err(401))
        }
    }
    #[test]
    fn foreign_user() {
        let mut p = principal();
        p.profile = Some("other".into());
        assert_eq!(invoke(&fixture(), "/alpha", Some(&p)), Err(403))
    }
    #[test]
    fn native_user() {
        let mut p = principal();
        p.source = Source::Native;
        assert!(invoke(&fixture(), "/alpha", Some(&p)).is_ok())
    }
    #[test]
    fn unavailable() {
        let db = Connection::open_in_memory().unwrap();
        assert_eq!(call(&db, "/stats"), Err(503));
        assert!(db.is_autocommit())
    }
    #[test]
    fn hidden_and_other() {
        for assignment in ["hidden=1", "archived=2", "profile_name='foreign'"] {
            let db = fixture();
            db.execute_batch(&format!(
                "UPDATE sessions SET {assignment} WHERE id='alpha'"
            ))
            .unwrap();
            for path in [
                "/alpha",
                "/alpha/export",
                "/alpha/mutation-snapshot",
                "/alpha/timeline",
                "/alpha/messages",
                "/alpha/messages/1",
                "/alpha/latest-descendant",
                "/alpha/messages/around?row_id=1",
            ] {
                assert_eq!(call(&db, path), Err(404), "{assignment} {path}")
            }
        }
    }
    #[test]
    fn mixed_store() {
        let db = fixture();
        db.execute(
            "UPDATE sessions SET profile_name='foreign' WHERE id='beta'",
            [],
        )
        .unwrap();
        assert_eq!(call(&db, "/search?q=alpha"), Err(403))
    }
    #[test]
    fn protected_ancestor() {
        let db = chain();
        db.execute(
            "UPDATE sessions SET profile_name='foreign' WHERE id='alpha'",
            [],
        )
        .unwrap();
        for path in [
            "/beta/messages",
            "/beta/messages/1",
            "/beta/timeline",
            "/beta/messages/around?row_id=1",
        ] {
            assert_eq!(call(&db, path), Err(404))
        }
    }
}
