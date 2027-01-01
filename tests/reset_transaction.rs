#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/reset.rs"]
pub mod reset;
use fixture::*;
use reset::*;
#[test]
fn reset_moves_the_route_without_copying_chat_state() {
    let mut db = ready();
    let original = saved(&db);
    let reply = issue(&mut db, 0).unwrap();
    let result = &reply["result"];
    assert_eq!(result["previous_target_session_id"], root());
    assert_eq!(result["execution_generation"], 1);
    assert_eq!(result["revision"], 1);
    assert_eq!(result["session_id"], root());
    let id = result["target_session_id"].as_str().unwrap();
    assert_eq!(id.len(), 32);
    assert_ne!(id, root());
    assert!(rows(&db, id).is_empty());
    assert_eq!(rows(&db, &root())[0]["content"], "old prompt");
    let v = saved(&db);
    assert_eq!(v["lineage"], json!([root(), id]));
    for field in [
        "extension",
        "picks",
        "policy",
        "principal_id",
        "route",
        "request_id",
    ] {
        assert_eq!(v[field], original[field])
    }
    assert_eq!(routed(&db), v["entry"]);
    let e = &v["entry"];
    assert_eq!(e["session_id"], id);
    assert_eq!(e["is_fresh_reset"], true);
    assert_eq!(e["created_at"], e["updated_at"]);
    assert_ne!(e["created_at"], "old");
    for field in [
        "session_key",
        "platform",
        "origin",
        "chat_type",
        "display_name",
    ] {
        assert_eq!(e[field], original["entry"][field])
    }
    for field in [
        "input_tokens",
        "message_count",
        "compression_count",
        "transient",
    ] {
        assert!(e.get(field).is_none())
    }
    assert_eq!(count(&db,"SELECT count(*) FROM sessions WHERE ended_at IS NOT NULL AND end_reason='session_reset' AND turn_started_at IS NULL AND title='親'"),1);
    assert_eq!(count(&db,"SELECT count(*) FROM sessions WHERE phase='new' AND row_count=0 AND title IS NULL AND project_id IS NULL AND hidden=0 AND pinned=0 AND system_prompt_hash IS NULL AND turn_started_at IS NULL AND json_extract(todos,'$.revision')=0 AND json_array_length(todos,'$.todos')=0"),1);
    assert_eq!(count(&db,"SELECT count(*) FROM sessions WHERE json_extract(model_config,'$._reset_from')=parent_session_id AND json_extract(model_config,'$._voice_chat') IS NULL AND created_source='desktop' AND source='acp' AND git_branch='topic' AND git_repo_root='repo' AND tool_names='tools' AND thread_id='thread' AND display_name='client' AND profile_name='work' AND chat_type='dm' AND model='chosen' AND cwd='new-dir'"),1);
    assert_eq!(conversation_generation(&db, "local", &route()).unwrap(), 1);
    let retry = issue(&mut db, 0).unwrap();
    assert_eq!(retry["result"], *result);
    assert_eq!(retry["replayed"], true);
    assert_eq!(count(&db, "SELECT count(*) FROM sessions"), 2);
    assert_eq!(saved(&db), v);
}
mod policy {
    use super::*;
    fn check(source: &str, prior: &str, cwd: &str) {
        let mut db = ready();
        let mut v = saved(&db);
        v["policy"]["source"] = json!(source);
        v["policy"]["cwd"] = match cwd {
            "empty" => json!(""),
            "path" => json!("new"),
            _ => Value::Null,
        };
        save(&db, &v);
        db.execute(
            "UPDATE sessions SET created_source=?",
            [if prior == "none" { None } else { Some(prior) }],
        )
        .unwrap();
        let r = issue(&mut db, 0).unwrap();
        let id = r["result"]["target_session_id"].as_str().unwrap();
        let (s, surface, dir): (String, Option<String>, String) = db
            .query_row(
                "SELECT source,created_source,cwd FROM sessions WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(s, source);
        let actual = if matches!(prior, "none" | "local" | "unknown") {
            source
        } else {
            prior
        };
        assert_eq!(
            surface.as_deref(),
            match actual {
                "gui" => Some("desktop"),
                "unknown" | "local" => None,
                x => Some(x),
            }
        );
        assert_eq!(dir, if cwd == "path" { "new" } else { "old-dir" });
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(acp_none_none, "acp", "none", "none");
    case!(acp_none_empty, "acp", "none", "empty");
    case!(acp_none_path, "acp", "none", "path");
    case!(acp_gui_none, "acp", "gui", "none");
    case!(acp_gui_empty, "acp", "gui", "empty");
    case!(acp_gui_path, "acp", "gui", "path");
    case!(acp_local_none, "acp", "local", "none");
    case!(acp_local_empty, "acp", "local", "empty");
    case!(acp_local_path, "acp", "local", "path");
    case!(acp_unknown_none, "acp", "unknown", "none");
    case!(acp_unknown_empty, "acp", "unknown", "empty");
    case!(acp_unknown_path, "acp", "unknown", "path");
    case!(acp_acp_none, "acp", "acp", "none");
    case!(acp_acp_empty, "acp", "acp", "empty");
    case!(acp_acp_path, "acp", "acp", "path");
    case!(local_none_none, "local", "none", "none");
    case!(local_none_empty, "local", "none", "empty");
    case!(local_none_path, "local", "none", "path");
    case!(local_gui_none, "local", "gui", "none");
    case!(local_gui_empty, "local", "gui", "empty");
    case!(local_gui_path, "local", "gui", "path");
    case!(local_local_none, "local", "local", "none");
    case!(local_local_empty, "local", "local", "empty");
    case!(local_local_path, "local", "local", "path");
    case!(local_unknown_none, "local", "unknown", "none");
    case!(local_unknown_empty, "local", "unknown", "empty");
    case!(local_unknown_path, "local", "unknown", "path");
    case!(local_acp_none, "local", "acp", "none");
    case!(local_acp_empty, "local", "acp", "empty");
    case!(local_acp_path, "local", "acp", "path");
    case!(gui_none_none, "gui", "none", "none");
    case!(gui_none_empty, "gui", "none", "empty");
    case!(gui_none_path, "gui", "none", "path");
    case!(gui_gui_none, "gui", "gui", "none");
    case!(gui_gui_empty, "gui", "gui", "empty");
    case!(gui_gui_path, "gui", "gui", "path");
    case!(gui_local_none, "gui", "local", "none");
    case!(gui_local_empty, "gui", "local", "empty");
    case!(gui_local_path, "gui", "local", "path");
    case!(gui_unknown_none, "gui", "unknown", "none");
    case!(gui_unknown_empty, "gui", "unknown", "empty");
    case!(gui_unknown_path, "gui", "unknown", "path");
    case!(gui_acp_none, "gui", "acp", "none");
    case!(gui_acp_empty, "gui", "acp", "empty");
    case!(gui_acp_path, "gui", "acp", "path");
    case!(unknown_none_none, "unknown", "none", "none");
    case!(unknown_none_empty, "unknown", "none", "empty");
    case!(unknown_none_path, "unknown", "none", "path");
    case!(unknown_gui_none, "unknown", "gui", "none");
    case!(unknown_gui_empty, "unknown", "gui", "empty");
    case!(unknown_gui_path, "unknown", "gui", "path");
    case!(unknown_local_none, "unknown", "local", "none");
    case!(unknown_local_empty, "unknown", "local", "empty");
    case!(unknown_local_path, "unknown", "local", "path");
    case!(unknown_unknown_none, "unknown", "unknown", "none");
    case!(unknown_unknown_empty, "unknown", "unknown", "empty");
    case!(unknown_unknown_path, "unknown", "unknown", "path");
    case!(unknown_acp_none, "unknown", "acp", "none");
    case!(unknown_acp_empty, "unknown", "acp", "empty");
    case!(unknown_acp_path, "unknown", "acp", "path");
    case!(desktop_none_none, "desktop", "none", "none");
    case!(desktop_none_empty, "desktop", "none", "empty");
    case!(desktop_none_path, "desktop", "none", "path");
    case!(desktop_gui_none, "desktop", "gui", "none");
    case!(desktop_gui_empty, "desktop", "gui", "empty");
    case!(desktop_gui_path, "desktop", "gui", "path");
    case!(desktop_local_none, "desktop", "local", "none");
    case!(desktop_local_empty, "desktop", "local", "empty");
    case!(desktop_local_path, "desktop", "local", "path");
    case!(desktop_unknown_none, "desktop", "unknown", "none");
    case!(desktop_unknown_empty, "desktop", "unknown", "empty");
    case!(desktop_unknown_path, "desktop", "unknown", "path");
    case!(desktop_acp_none, "desktop", "acp", "none");
    case!(desktop_acp_empty, "desktop", "acp", "empty");
    case!(desktop_acp_path, "desktop", "acp", "path");
}
mod atomic {
    use super::*;
    fn check(stage: &str, mode: &str) {
        let mut db = ready();
        let original = saved(&db);
        let event = match stage {
            "child" => "INSERT ON sessions",
            "parent" => "UPDATE OF end_reason ON sessions",
            "revision" => "UPDATE OF runtime_revision ON sessions",
            "generation" => "UPDATE OF runtime_generation ON sessions",
            "affinity" => "INSERT ON conversation_generations",
            "route" => "UPDATE ON gateway_routing",
            "policy" => "UPDATE ON state_meta",
            _ => "INSERT ON state_meta",
        };
        let error = if mode == "abort" {
            "ABORT,'denied'"
        } else {
            "IGNORE"
        };
        db.execute_batch(&format!(
            "CREATE TRIGGER fault BEFORE {event} BEGIN SELECT RAISE({error}); END;"
        ))
        .unwrap();
        assert!(issue(&mut db, 0).is_err());
        unchanged(&db, &original);
        assert_eq!(routed(&db), original["entry"]);
        db.execute_batch("DROP TRIGGER fault").unwrap();
        assert_eq!(issue(&mut db, 0).unwrap()["replayed"], false);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(child_abort, "child", "abort");
    case!(child_ignore, "child", "ignore");
    case!(parent_abort, "parent", "abort");
    case!(parent_ignore, "parent", "ignore");
    case!(revision_abort, "revision", "abort");
    case!(revision_ignore, "revision", "ignore");
    case!(generation_abort, "generation", "abort");
    case!(generation_ignore, "generation", "ignore");
    case!(affinity_abort, "affinity", "abort");
    case!(affinity_ignore, "affinity", "ignore");
    case!(route_abort, "route", "abort");
    case!(route_ignore, "route", "ignore");
    case!(policy_abort, "policy", "abort");
    case!(policy_ignore, "policy", "ignore");
    case!(receipt_abort, "receipt", "abort");
    case!(receipt_ignore, "receipt", "ignore");
}
