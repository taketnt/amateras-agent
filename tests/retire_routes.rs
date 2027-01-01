#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/reset.rs"]
pub mod reset;
use fixture::*;
use reset::*;
#[path = "transfer/retirement.rs"]
pub mod retirement;
use retirement::*;
use std::collections::HashSet;
mod redact {
    use super::*;
    fn check(key: &str, content: &str, container: &str) {
        let mut db = database();
        let sid = "会話:α";
        let mut body =
            json!({"session_id":"else","revision":9,"execution_generation":8,"operation":"rewind"});
        match key {
            "session" => body["session_id"] = json!(sid),
            "target" => body["target_session_id"] = json!(sid),
            "previous" => body["previous_target_session_id"] = json!(sid),
            "message" => body["target_message"] = json!({"session_id":sid,"content":"private"}),
            _ => {}
        }
        if matches!(content, "ask" | "all") {
            body["target_message"]["content"] = json!("private")
        }
        if matches!(content, "title" | "all") {
            body["title"] = json!("private")
        }
        if matches!(content, "summary" | "all") {
            body["summary"] = json!("private")
        }
        let k = if container == "other" {
            "other.mutation.v1.a"
        } else {
            "gateway.mutation.v1.a"
        };
        let record = if container == "nested" {
            json!({"digest":"hash","result":{"nested":body}})
        } else {
            json!({"digest":"hash","result":body})
        };
        put(&db, k, record.clone());
        db.execute(
            "INSERT INTO state_meta VALUES('gateway.mutation.v1.bad','bad')",
            [],
        )
        .unwrap();
        let tx = db.transaction().unwrap();
        retire_mutation_receipts(&tx, &[sid.into()]).unwrap();
        retire_mutation_receipts(&tx, &[sid.into()]).unwrap();
        tx.commit().unwrap();
        let mut expected = record.clone();
        if key != "unrelated" && container == "plain" {
            for field in ["target_message", "title", "summary"] {
                if let Some(cell) = expected["result"].get_mut(field) {
                    *cell = Value::Null
                }
            }
        }
        assert_eq!(meta(&db, k).unwrap(), expected);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(session_ask_plain, "session", "ask", "plain");
    case!(session_ask_nested, "session", "ask", "nested");
    case!(session_ask_other, "session", "ask", "other");
    case!(session_title_plain, "session", "title", "plain");
    case!(session_title_nested, "session", "title", "nested");
    case!(session_title_other, "session", "title", "other");
    case!(session_summary_plain, "session", "summary", "plain");
    case!(session_summary_nested, "session", "summary", "nested");
    case!(session_summary_other, "session", "summary", "other");
    case!(session_all_plain, "session", "all", "plain");
    case!(session_all_nested, "session", "all", "nested");
    case!(session_all_other, "session", "all", "other");
    case!(session_none_plain, "session", "none", "plain");
    case!(session_none_nested, "session", "none", "nested");
    case!(session_none_other, "session", "none", "other");
    case!(target_ask_plain, "target", "ask", "plain");
    case!(target_ask_nested, "target", "ask", "nested");
    case!(target_ask_other, "target", "ask", "other");
    case!(target_title_plain, "target", "title", "plain");
    case!(target_title_nested, "target", "title", "nested");
    case!(target_title_other, "target", "title", "other");
    case!(target_summary_plain, "target", "summary", "plain");
    case!(target_summary_nested, "target", "summary", "nested");
    case!(target_summary_other, "target", "summary", "other");
    case!(target_all_plain, "target", "all", "plain");
    case!(target_all_nested, "target", "all", "nested");
    case!(target_all_other, "target", "all", "other");
    case!(target_none_plain, "target", "none", "plain");
    case!(target_none_nested, "target", "none", "nested");
    case!(target_none_other, "target", "none", "other");
    case!(previous_ask_plain, "previous", "ask", "plain");
    case!(previous_ask_nested, "previous", "ask", "nested");
    case!(previous_ask_other, "previous", "ask", "other");
    case!(previous_title_plain, "previous", "title", "plain");
    case!(previous_title_nested, "previous", "title", "nested");
    case!(previous_title_other, "previous", "title", "other");
    case!(previous_summary_plain, "previous", "summary", "plain");
    case!(previous_summary_nested, "previous", "summary", "nested");
    case!(previous_summary_other, "previous", "summary", "other");
    case!(previous_all_plain, "previous", "all", "plain");
    case!(previous_all_nested, "previous", "all", "nested");
    case!(previous_all_other, "previous", "all", "other");
    case!(previous_none_plain, "previous", "none", "plain");
    case!(previous_none_nested, "previous", "none", "nested");
    case!(previous_none_other, "previous", "none", "other");
    case!(message_ask_plain, "message", "ask", "plain");
    case!(message_ask_nested, "message", "ask", "nested");
    case!(message_ask_other, "message", "ask", "other");
    case!(message_title_plain, "message", "title", "plain");
    case!(message_title_nested, "message", "title", "nested");
    case!(message_title_other, "message", "title", "other");
    case!(message_summary_plain, "message", "summary", "plain");
    case!(message_summary_nested, "message", "summary", "nested");
    case!(message_summary_other, "message", "summary", "other");
    case!(message_all_plain, "message", "all", "plain");
    case!(message_all_nested, "message", "all", "nested");
    case!(message_all_other, "message", "all", "other");
    case!(message_none_plain, "message", "none", "plain");
    case!(message_none_nested, "message", "none", "nested");
    case!(message_none_other, "message", "none", "other");
    case!(unrelated_ask_plain, "unrelated", "ask", "plain");
    case!(unrelated_ask_nested, "unrelated", "ask", "nested");
    case!(unrelated_ask_other, "unrelated", "ask", "other");
    case!(unrelated_title_plain, "unrelated", "title", "plain");
    case!(unrelated_title_nested, "unrelated", "title", "nested");
    case!(unrelated_title_other, "unrelated", "title", "other");
    case!(unrelated_summary_plain, "unrelated", "summary", "plain");
    case!(unrelated_summary_nested, "unrelated", "summary", "nested");
    case!(unrelated_summary_other, "unrelated", "summary", "other");
    case!(unrelated_all_plain, "unrelated", "all", "plain");
    case!(unrelated_all_nested, "unrelated", "all", "nested");
    case!(unrelated_all_other, "unrelated", "all", "other");
    case!(unrelated_none_plain, "unrelated", "none", "plain");
    case!(unrelated_none_nested, "unrelated", "none", "nested");
    case!(unrelated_none_other, "unrelated", "none", "other");
}
mod horizon {
    use super::*;
    fn check(prior: &str, mode: &str, kind: &str) {
        let mut db = database();
        let sid = match kind {
            "short" => "a",
            "unicode" => "相談🌙",
            "colon" => "chat:1",
            _ => "*?[x]_",
        };
        let k = format!("{RETIRED_PREFIX}{sid}");
        match prior {
            "none" => {}
            "bad" => {
                db.execute("INSERT INTO state_meta VALUES(?,'not-json')", [&k])
                    .unwrap();
            }
            "permanent" => put(&db, &k, json!({"own":true,"retired_at":1})),
            "unscoped" => put(&db, &k, json!({"retired_at":1})),
            _ => put(&db, &k, json!({"expires":true,"retired_at":1})),
        }
        let sweep = mode == "sweep";
        let expiring = if sweep {
            HashSet::from([sid.to_owned()])
        } else {
            HashSet::new()
        };
        let tx = db.transaction().unwrap();
        retire_routes(&tx, &[sid.into()], &expiring, 2.).unwrap();
        tx.commit().unwrap();
        assert!(retired_session(&db, sid).unwrap());
        if prior == "bad" && sweep {
            return;
        }
        let v = meta(&db, &k).unwrap();
        let old = sweep && !matches!(prior, "none" | "expiring");
        assert_eq!(v["retired_at"].as_f64().unwrap(), if old { 1. } else { 2. });
        assert_eq!(v["expires"] == true, sweep && !old);
        assert_eq!(v["own"] == true, !matches!(prior, "unscoped" | "bad"));
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(none_sweep_short, "none", "sweep", "short");
    case!(none_sweep_unicode, "none", "sweep", "unicode");
    case!(none_sweep_colon, "none", "sweep", "colon");
    case!(none_sweep_wildcard, "none", "sweep", "wildcard");
    case!(none_delete_short, "none", "delete", "short");
    case!(none_delete_unicode, "none", "delete", "unicode");
    case!(none_delete_colon, "none", "delete", "colon");
    case!(none_delete_wildcard, "none", "delete", "wildcard");
    case!(permanent_sweep_short, "permanent", "sweep", "short");
    case!(permanent_sweep_unicode, "permanent", "sweep", "unicode");
    case!(permanent_sweep_colon, "permanent", "sweep", "colon");
    case!(permanent_sweep_wildcard, "permanent", "sweep", "wildcard");
    case!(permanent_delete_short, "permanent", "delete", "short");
    case!(permanent_delete_unicode, "permanent", "delete", "unicode");
    case!(permanent_delete_colon, "permanent", "delete", "colon");
    case!(permanent_delete_wildcard, "permanent", "delete", "wildcard");
    case!(unscoped_sweep_short, "unscoped", "sweep", "short");
    case!(unscoped_sweep_unicode, "unscoped", "sweep", "unicode");
    case!(unscoped_sweep_colon, "unscoped", "sweep", "colon");
    case!(unscoped_sweep_wildcard, "unscoped", "sweep", "wildcard");
    case!(unscoped_delete_short, "unscoped", "delete", "short");
    case!(unscoped_delete_unicode, "unscoped", "delete", "unicode");
    case!(unscoped_delete_colon, "unscoped", "delete", "colon");
    case!(unscoped_delete_wildcard, "unscoped", "delete", "wildcard");
    case!(expiring_sweep_short, "expiring", "sweep", "short");
    case!(expiring_sweep_unicode, "expiring", "sweep", "unicode");
    case!(expiring_sweep_colon, "expiring", "sweep", "colon");
    case!(expiring_sweep_wildcard, "expiring", "sweep", "wildcard");
    case!(expiring_delete_short, "expiring", "delete", "short");
    case!(expiring_delete_unicode, "expiring", "delete", "unicode");
    case!(expiring_delete_colon, "expiring", "delete", "colon");
    case!(expiring_delete_wildcard, "expiring", "delete", "wildcard");
    case!(bad_sweep_short, "bad", "sweep", "short");
    case!(bad_sweep_unicode, "bad", "sweep", "unicode");
    case!(bad_sweep_colon, "bad", "sweep", "colon");
    case!(bad_sweep_wildcard, "bad", "sweep", "wildcard");
    case!(bad_delete_short, "bad", "delete", "short");
    case!(bad_delete_unicode, "bad", "delete", "unicode");
    case!(bad_delete_colon, "bad", "delete", "colon");
    case!(bad_delete_wildcard, "bad", "delete", "wildcard");
}
mod isolation {
    use super::*;
    fn check(kind: &str, suffix: &str, scope: &str) {
        let mut db = database();
        let sid = match kind {
            "plain" => "chat",
            "unicode" => "日本語",
            "nested" => "org:chat",
            _ => "[*]%_",
        };
        let other = match suffix {
            "similar" => format!("{sid}2"),
            "shorter" => sid.chars().take(2).collect(),
            "longer" => format!("{sid}:child"),
            _ => "else".into(),
        };
        let prefixes = [
            "gateway.api.settings.v1.",
            "gateway.queue_hold.v1.",
            "codex.persistent_turn.v1.",
            "gateway.viewer_close.v1:",
            "gateway.prompts.v1.",
        ];
        for id in [sid, &other] {
            for prefix in prefixes {
                put(&db, &format!("{prefix}{id}"), json!({"private":true}))
            }
            for digest in ["route1", "route2"] {
                put(&db, &format!("provider_outage:{id}:{digest}"), json!(true))
            }
            db.execute(
                "INSERT INTO gateway_routing VALUES(?,?,?,0)",
                params![
                    if scope == "empty" { "" } else { "work" },
                    id,
                    json!({"session_id":id}).to_string()
                ],
            )
            .unwrap();
        }
        db.execute_batch("INSERT INTO gateway_routing VALUES('','malformed','invalid',0)")
            .unwrap();
        let tx = db.transaction().unwrap();
        retire_routes(&tx, &[sid.into()], &HashSet::new(), 3.).unwrap();
        tx.commit().unwrap();
        for prefix in prefixes {
            assert!(meta(&db, &format!("{prefix}{sid}")).is_none());
            assert!(meta(&db, &format!("{prefix}{other}")).is_some())
        }
        for digest in ["route1", "route2"] {
            assert!(meta(&db, &format!("provider_outage:{sid}:{digest}")).is_none());
            assert!(meta(&db, &format!("provider_outage:{other}:{digest}")).is_some())
        }
        assert_eq!(count(&db, "SELECT count(*) FROM gateway_routing"), 2);
        assert_eq!(
            db.query_row(
                "SELECT session_key FROM gateway_routing WHERE json_valid(entry_json)",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            other
        )
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(plain_similar_profile, "plain", "similar", "profile");
    case!(plain_similar_empty, "plain", "similar", "empty");
    case!(plain_shorter_profile, "plain", "shorter", "profile");
    case!(plain_shorter_empty, "plain", "shorter", "empty");
    case!(plain_longer_profile, "plain", "longer", "profile");
    case!(plain_longer_empty, "plain", "longer", "empty");
    case!(plain_unrelated_profile, "plain", "unrelated", "profile");
    case!(plain_unrelated_empty, "plain", "unrelated", "empty");
    case!(unicode_similar_profile, "unicode", "similar", "profile");
    case!(unicode_similar_empty, "unicode", "similar", "empty");
    case!(unicode_shorter_profile, "unicode", "shorter", "profile");
    case!(unicode_shorter_empty, "unicode", "shorter", "empty");
    case!(unicode_longer_profile, "unicode", "longer", "profile");
    case!(unicode_longer_empty, "unicode", "longer", "empty");
    case!(unicode_unrelated_profile, "unicode", "unrelated", "profile");
    case!(unicode_unrelated_empty, "unicode", "unrelated", "empty");
    case!(nested_similar_profile, "nested", "similar", "profile");
    case!(nested_similar_empty, "nested", "similar", "empty");
    case!(nested_shorter_profile, "nested", "shorter", "profile");
    case!(nested_shorter_empty, "nested", "shorter", "empty");
    case!(nested_longer_profile, "nested", "longer", "profile");
    case!(nested_longer_empty, "nested", "longer", "empty");
    case!(nested_unrelated_profile, "nested", "unrelated", "profile");
    case!(nested_unrelated_empty, "nested", "unrelated", "empty");
    case!(glob_similar_profile, "glob", "similar", "profile");
    case!(glob_similar_empty, "glob", "similar", "empty");
    case!(glob_shorter_profile, "glob", "shorter", "profile");
    case!(glob_shorter_empty, "glob", "shorter", "empty");
    case!(glob_longer_profile, "glob", "longer", "profile");
    case!(glob_longer_empty, "glob", "longer", "empty");
    case!(glob_unrelated_profile, "glob", "unrelated", "profile");
    case!(glob_unrelated_empty, "glob", "unrelated", "empty");
}

#[test]
fn spillover_and_unshared_prompt_cleanup() {
    let mut db = ready();
    db.execute_batch("INSERT INTO system_prompts VALUES('hash','private'),('shared','kept'),('tools','kept');
 INSERT INTO sessions(id,revision,phase,row_count,todos,system_prompt_hash,tool_names) VALUES('other',0,'new',0,'{}','shared','tools');
 CREATE TABLE messages_compaction_archive(session_id TEXT,body TEXT);
 INSERT INTO messages_compaction_archive VALUES('other','kept')").unwrap();
    db.execute(
        "INSERT INTO messages_compaction_archive VALUES(?,'private')",
        [root()],
    )
    .unwrap();
    append(
        &db,
        &root(),
        json!({"content":"cache/spillover/first","api_content":"cache/pruned/second"}),
    );
    append(&db, "other", json!({"content":"cache/spillover/other"}));
    remove(&mut db, &root(), false, true).unwrap();
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM system_prompts WHERE prompt='kept'"
        ),
        2
    );
    assert_eq!(count(&db, "SELECT count(*) FROM system_prompts"), 2);
    assert_eq!(
        count(&db, "SELECT count(*) FROM messages_compaction_archive"),
        1
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM state_meta WHERE key GLOB 'gateway.spillover.retired.v1.*'"
        ),
        2
    );
    assert!(meta(&db, "gateway.spillover.retired.v1.other").is_none());
}
