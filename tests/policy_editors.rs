#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;

#[path = "transfer/compaction.rs"]
pub mod compaction;
#[path = "transfer/policy.rs"]
pub mod policy;
#[path = "transfer/reset.rs"]
pub mod reset;
use policy::*;

use client::*;
mod editor {
    use super::*;
    fn check(depth: usize, transport: &str, selection: &str, change: &str) {
        let (db, repo, _) = ready(depth, "acp", false);
        let indexes = match selection {
            "first" => vec![0],
            "second" => vec![1],
            "none" => vec![],
            _ => vec![0, 1],
        };
        let names = indexes
            .iter()
            .map(|&i| ["one", "two"][i])
            .collect::<Vec<_>>();
        let mut h = Owner {
            connected: Some(indexes.clone()),
            schemas: if indexes.is_empty() {
                vec![]
            } else {
                vec![json!({"name":"find"})]
            },
            ..Default::default()
        };
        let make = |name: &str, secret: &str| {
            if transport == "stdio" {
                json!({"type":"stdio","name":name,"command":"unexecuted","args":["--example"],"env":[{"name":"VALUE","value":secret}]})
            } else {
                let mut v = server(name, secret);
                v["type"] = json!(transport);
                v
            }
        };
        let first = json!([make("one", "old-private"), make("two", "other-private")]);
        let p = command("editor_mcp", json!({"mcp_servers":first}));
        let result = run(&repo, &mut h, &p).unwrap();
        assert_eq!(result["mcp_servers"], json!(names));
        assert_eq!(result["tools_changed"], !indexes.is_empty());
        assert_eq!(
            h.events,
            ["commit", "install", "evict", "schedule", "update"]
        );
        assert_eq!(h.installed, Some(first.clone()));
        let stored_first = stored(&db);
        let old: Value =
            serde_json::from_str(stored_first["editor_mcp_json"].as_str().unwrap()).unwrap();
        assert_eq!(old["scope"], session_scope("work", &root()));
        assert_eq!(old["fingerprint"], fingerprint(&first));
        assert_eq!(old["names"].as_object().unwrap().len(), names.len());
        assert_eq!(
            stored_first["toolsets"].as_array().unwrap().len(),
            names.len() + 1
        );
        for index in &indexes {
            let tool = old["names"][index.to_string()].as_str().unwrap();
            assert!(stored_first["toolsets"]
                .as_array()
                .unwrap()
                .contains(&json!(format!("mcp-{tool}"))))
        }
        let next = if change == "clear" {
            json!([])
        } else {
            json!([make("one", "new-private"), make("two", "other-private")])
        };
        if change == "schemas" {
            h.schemas.push(json!({"name":"another"}))
        }
        let mut q = command("editor_mcp", json!({"mcp_servers":next}));
        assert_eq!(
            run(&repo, &mut h, &q).unwrap_err().reason,
            "admission_conflict"
        );
        assert_eq!(h.times("discover"), 1);
        q["expected_revision"] = json!(1);
        q["expected_generation"] = json!(1);
        q["request_id"] = json!("rotate");
        let second = run(&repo, &mut h, &q).unwrap();
        assert_eq!(
            second["tools_changed"],
            change == "schemas" || (change == "clear" && !indexes.is_empty())
        );
        let saved = stored(&db);
        if change == "clear" {
            assert_eq!(saved["toolsets"], json!(["base"]));
            assert!(saved["editor_mcp_json"].is_null());
            assert_eq!(second["mcp_servers"], json!([]))
        } else {
            let current: Value =
                serde_json::from_str(saved["editor_mcp_json"].as_str().unwrap()).unwrap();
            assert_eq!(current["fingerprint"], fingerprint(&next));
            assert_eq!(current["names"], old["names"]);
            assert_eq!(current["schemas"], json!(h.schemas))
        }
        h.events.clear();
        assert_eq!(run(&repo, &mut h, &p).unwrap(), result);
        assert!(h.events.is_empty());
        assert_eq!(h.installed, Some(next.clone()));
        assert_eq!(run(&repo, &mut h, &q).unwrap(), second);
        assert_eq!(h.events, ["install", "evict", "schedule"]);
        assert_eq!(h.times("discover"), if change == "clear" { 1 } else { 2 });
        let all: String = db
            .query_row("SELECT group_concat(value) FROM state_meta", [], |r| {
                r.get(0)
            })
            .unwrap();
        for forbidden in [
            "old-private",
            "other-private",
            "new-private",
            "unexecuted",
            "https://local.invalid",
            "X-Private",
        ] {
            assert!(!all.contains(forbidden));
            assert!(!result.to_string().contains(forbidden));
            assert!(!second.to_string().contains(forbidden))
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_http_all_rotate, 0, "http", "all", "rotate");
    case!(root_http_all_schemas, 0, "http", "all", "schemas");
    case!(root_http_all_clear, 0, "http", "all", "clear");
    case!(root_http_first_rotate, 0, "http", "first", "rotate");
    case!(root_http_first_schemas, 0, "http", "first", "schemas");
    case!(root_http_first_clear, 0, "http", "first", "clear");
    case!(root_http_second_rotate, 0, "http", "second", "rotate");
    case!(root_http_second_schemas, 0, "http", "second", "schemas");
    case!(root_http_second_clear, 0, "http", "second", "clear");
    case!(root_http_none_rotate, 0, "http", "none", "rotate");
    case!(root_http_none_schemas, 0, "http", "none", "schemas");
    case!(root_http_none_clear, 0, "http", "none", "clear");
    case!(root_sse_all_rotate, 0, "sse", "all", "rotate");
    case!(root_sse_all_schemas, 0, "sse", "all", "schemas");
    case!(root_sse_all_clear, 0, "sse", "all", "clear");
    case!(root_sse_first_rotate, 0, "sse", "first", "rotate");
    case!(root_sse_first_schemas, 0, "sse", "first", "schemas");
    case!(root_sse_first_clear, 0, "sse", "first", "clear");
    case!(root_sse_second_rotate, 0, "sse", "second", "rotate");
    case!(root_sse_second_schemas, 0, "sse", "second", "schemas");
    case!(root_sse_second_clear, 0, "sse", "second", "clear");
    case!(root_sse_none_rotate, 0, "sse", "none", "rotate");
    case!(root_sse_none_schemas, 0, "sse", "none", "schemas");
    case!(root_sse_none_clear, 0, "sse", "none", "clear");
    case!(root_stdio_all_rotate, 0, "stdio", "all", "rotate");
    case!(root_stdio_all_schemas, 0, "stdio", "all", "schemas");
    case!(root_stdio_all_clear, 0, "stdio", "all", "clear");
    case!(root_stdio_first_rotate, 0, "stdio", "first", "rotate");
    case!(root_stdio_first_schemas, 0, "stdio", "first", "schemas");
    case!(root_stdio_first_clear, 0, "stdio", "first", "clear");
    case!(root_stdio_second_rotate, 0, "stdio", "second", "rotate");
    case!(root_stdio_second_schemas, 0, "stdio", "second", "schemas");
    case!(root_stdio_second_clear, 0, "stdio", "second", "clear");
    case!(root_stdio_none_rotate, 0, "stdio", "none", "rotate");
    case!(root_stdio_none_schemas, 0, "stdio", "none", "schemas");
    case!(root_stdio_none_clear, 0, "stdio", "none", "clear");
    case!(child_http_all_rotate, 1, "http", "all", "rotate");
    case!(child_http_all_schemas, 1, "http", "all", "schemas");
    case!(child_http_all_clear, 1, "http", "all", "clear");
    case!(child_http_first_rotate, 1, "http", "first", "rotate");
    case!(child_http_first_schemas, 1, "http", "first", "schemas");
    case!(child_http_first_clear, 1, "http", "first", "clear");
    case!(child_http_second_rotate, 1, "http", "second", "rotate");
    case!(child_http_second_schemas, 1, "http", "second", "schemas");
    case!(child_http_second_clear, 1, "http", "second", "clear");
    case!(child_http_none_rotate, 1, "http", "none", "rotate");
    case!(child_http_none_schemas, 1, "http", "none", "schemas");
    case!(child_http_none_clear, 1, "http", "none", "clear");
    case!(child_sse_all_rotate, 1, "sse", "all", "rotate");
    case!(child_sse_all_schemas, 1, "sse", "all", "schemas");
    case!(child_sse_all_clear, 1, "sse", "all", "clear");
    case!(child_sse_first_rotate, 1, "sse", "first", "rotate");
    case!(child_sse_first_schemas, 1, "sse", "first", "schemas");
    case!(child_sse_first_clear, 1, "sse", "first", "clear");
    case!(child_sse_second_rotate, 1, "sse", "second", "rotate");
    case!(child_sse_second_schemas, 1, "sse", "second", "schemas");
    case!(child_sse_second_clear, 1, "sse", "second", "clear");
    case!(child_sse_none_rotate, 1, "sse", "none", "rotate");
    case!(child_sse_none_schemas, 1, "sse", "none", "schemas");
    case!(child_sse_none_clear, 1, "sse", "none", "clear");
    case!(child_stdio_all_rotate, 1, "stdio", "all", "rotate");
    case!(child_stdio_all_schemas, 1, "stdio", "all", "schemas");
    case!(child_stdio_all_clear, 1, "stdio", "all", "clear");
    case!(child_stdio_first_rotate, 1, "stdio", "first", "rotate");
    case!(child_stdio_first_schemas, 1, "stdio", "first", "schemas");
    case!(child_stdio_first_clear, 1, "stdio", "first", "clear");
    case!(child_stdio_second_rotate, 1, "stdio", "second", "rotate");
    case!(child_stdio_second_schemas, 1, "stdio", "second", "schemas");
    case!(child_stdio_second_clear, 1, "stdio", "second", "clear");
    case!(child_stdio_none_rotate, 1, "stdio", "none", "rotate");
    case!(child_stdio_none_schemas, 1, "stdio", "none", "schemas");
    case!(child_stdio_none_clear, 1, "stdio", "none", "clear");
    case!(grandchild_http_all_rotate, 2, "http", "all", "rotate");
    case!(grandchild_http_all_schemas, 2, "http", "all", "schemas");
    case!(grandchild_http_all_clear, 2, "http", "all", "clear");
    case!(grandchild_http_first_rotate, 2, "http", "first", "rotate");
    case!(grandchild_http_first_schemas, 2, "http", "first", "schemas");
    case!(grandchild_http_first_clear, 2, "http", "first", "clear");
    case!(grandchild_http_second_rotate, 2, "http", "second", "rotate");
    case!(
        grandchild_http_second_schemas,
        2,
        "http",
        "second",
        "schemas"
    );
    case!(grandchild_http_second_clear, 2, "http", "second", "clear");
    case!(grandchild_http_none_rotate, 2, "http", "none", "rotate");
    case!(grandchild_http_none_schemas, 2, "http", "none", "schemas");
    case!(grandchild_http_none_clear, 2, "http", "none", "clear");
    case!(grandchild_sse_all_rotate, 2, "sse", "all", "rotate");
    case!(grandchild_sse_all_schemas, 2, "sse", "all", "schemas");
    case!(grandchild_sse_all_clear, 2, "sse", "all", "clear");
    case!(grandchild_sse_first_rotate, 2, "sse", "first", "rotate");
    case!(grandchild_sse_first_schemas, 2, "sse", "first", "schemas");
    case!(grandchild_sse_first_clear, 2, "sse", "first", "clear");
    case!(grandchild_sse_second_rotate, 2, "sse", "second", "rotate");
    case!(grandchild_sse_second_schemas, 2, "sse", "second", "schemas");
    case!(grandchild_sse_second_clear, 2, "sse", "second", "clear");
    case!(grandchild_sse_none_rotate, 2, "sse", "none", "rotate");
    case!(grandchild_sse_none_schemas, 2, "sse", "none", "schemas");
    case!(grandchild_sse_none_clear, 2, "sse", "none", "clear");
    case!(grandchild_stdio_all_rotate, 2, "stdio", "all", "rotate");
    case!(grandchild_stdio_all_schemas, 2, "stdio", "all", "schemas");
    case!(grandchild_stdio_all_clear, 2, "stdio", "all", "clear");
    case!(grandchild_stdio_first_rotate, 2, "stdio", "first", "rotate");
    case!(
        grandchild_stdio_first_schemas,
        2,
        "stdio",
        "first",
        "schemas"
    );
    case!(grandchild_stdio_first_clear, 2, "stdio", "first", "clear");
    case!(
        grandchild_stdio_second_rotate,
        2,
        "stdio",
        "second",
        "rotate"
    );
    case!(
        grandchild_stdio_second_schemas,
        2,
        "stdio",
        "second",
        "schemas"
    );
    case!(grandchild_stdio_second_clear, 2, "stdio", "second", "clear");
    case!(grandchild_stdio_none_rotate, 2, "stdio", "none", "rotate");
    case!(grandchild_stdio_none_schemas, 2, "stdio", "none", "schemas");
    case!(grandchild_stdio_none_clear, 2, "stdio", "none", "clear");
}
mod reject {
    use super::*;
    fn check(source: &str, fault: &str) {
        let (db, repo, _) = ready(0, source, false);
        let mut h = Owner::default();
        let original = stored(&db);
        let one = server("x", "private");
        let mut rows = json!([one]);
        match fault {
            "duplicate" => rows = json!([one, one]),
            "null" => rows = Value::Null,
            "object" => rows = json!({}),
            "many" => {
                rows = json!((0..17)
                    .map(|i| server(&format!("s{i}"), "key"))
                    .collect::<Vec<_>>())
            }
            "headers" => rows[0]["headers"] = json!({}),
            "env" => rows = json!([{"name":"test","command":"unused","args":[],"env":[true]}]),
            "args" => rows = json!([{"name":"test","command":"unused","args":[1],"env":[]}]),
            "url" => rows[0]["url"] = json!(false),
            "command" => rows = json!([{"name":"test","args":[],"env":[]}]),
            "type_" => rows[0]["type"] = json!("none"),
            "missing" => rows[0]["name"] = json!(""),
            "fingerprint" => rows = json!({"fingerprint":"fake"}),
            _ => rows[0]["headers"][0]["value"] = json!("x".repeat(65537)),
        }
        let p = command("editor_mcp", json!({"mcp_servers":rows}));
        assert_eq!(run(&repo, &mut h, &p).unwrap_err().reason, "invalid_params");
        assert_eq!(stored(&db), original);
        assert_eq!(h.times("discover"), 0);
        assert!(h.installed.is_none());
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap())
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(acp_duplicate, "acp", "duplicate");
    case!(acp_null, "acp", "null");
    case!(acp_object, "acp", "object");
    case!(acp_many, "acp", "many");
    case!(acp_headers, "acp", "headers");
    case!(acp_env, "acp", "env");
    case!(acp_args, "acp", "args");
    case!(acp_url, "acp", "url");
    case!(acp_command, "acp", "command");
    case!(acp_type_, "acp", "type_");
    case!(acp_missing, "acp", "missing");
    case!(acp_fingerprint, "acp", "fingerprint");
    case!(acp_large, "acp", "large");
    case!(cli_duplicate, "cli", "duplicate");
    case!(cli_null, "cli", "null");
    case!(cli_object, "cli", "object");
    case!(cli_many, "cli", "many");
    case!(cli_headers, "cli", "headers");
    case!(cli_env, "cli", "env");
    case!(cli_args, "cli", "args");
    case!(cli_url, "cli", "url");
    case!(cli_command, "cli", "command");
    case!(cli_type_, "cli", "type_");
    case!(cli_missing, "cli", "missing");
    case!(cli_fingerprint, "cli", "fingerprint");
    case!(cli_large, "cli", "large");
    case!(gui_duplicate, "gui", "duplicate");
    case!(gui_null, "gui", "null");
    case!(gui_object, "gui", "object");
    case!(gui_many, "gui", "many");
    case!(gui_headers, "gui", "headers");
    case!(gui_env, "gui", "env");
    case!(gui_args, "gui", "args");
    case!(gui_url, "gui", "url");
    case!(gui_command, "gui", "command");
    case!(gui_type_, "gui", "type_");
    case!(gui_missing, "gui", "missing");
    case!(gui_fingerprint, "gui", "fingerprint");
    case!(gui_large, "gui", "large");
    case!(tui_duplicate, "tui", "duplicate");
    case!(tui_null, "tui", "null");
    case!(tui_object, "tui", "object");
    case!(tui_many, "tui", "many");
    case!(tui_headers, "tui", "headers");
    case!(tui_env, "tui", "env");
    case!(tui_args, "tui", "args");
    case!(tui_url, "tui", "url");
    case!(tui_command, "tui", "command");
    case!(tui_type_, "tui", "type_");
    case!(tui_missing, "tui", "missing");
    case!(tui_fingerprint, "tui", "fingerprint");
    case!(tui_large, "tui", "large");
}
mod discovery {
    use super::*;
    fn check(depth: usize, fault: &str) {
        let (db, repo, _) = ready(
            depth,
            if fault == "non_editor" { "cli" } else { "acp" },
            false,
        );
        let mut h = Owner::default();
        let mut state = reset::saved(&db);
        let reason = match fault {
            "wrong_scope" => {
                state["policy"]["editor_mcp_json"] = json!("{\"scope\":\"other\"}");
                "revision_conflict"
            }
            "malformed" => {
                state["policy"]["editor_mcp_json"] = json!("broken");
                "storage_unavailable"
            }
            "disconnected" => {
                h.connected = Some(vec![9]);
                "invalid_params"
            }
            "denied" => {
                h.deny = Some(2);
                "permission_denied"
            }
            "broken" => {
                h.fail = "discover";
                "runtime_coordination_required"
            }
            _ => "invalid_params",
        };
        reset::save(&db, &state);
        assert_eq!(
            run(&repo, &mut h, &standard("editor_mcp"))
                .unwrap_err()
                .reason,
            reason
        );
        assert!(h.installed.is_none());
        assert_eq!(h.events, ["release"]);
        assert_eq!(reset::saved(&db), state)
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_wrong_scope, 0, "wrong_scope");
    case!(root_malformed, 0, "malformed");
    case!(root_disconnected, 0, "disconnected");
    case!(root_denied, 0, "denied");
    case!(root_broken, 0, "broken");
    case!(root_non_editor, 0, "non_editor");
    case!(child_wrong_scope, 1, "wrong_scope");
    case!(child_malformed, 1, "malformed");
    case!(child_disconnected, 1, "disconnected");
    case!(child_denied, 1, "denied");
    case!(child_broken, 1, "broken");
    case!(child_non_editor, 1, "non_editor");
    case!(grandchild_wrong_scope, 2, "wrong_scope");
    case!(grandchild_malformed, 2, "malformed");
    case!(grandchild_disconnected, 2, "disconnected");
    case!(grandchild_denied, 2, "denied");
    case!(grandchild_broken, 2, "broken");
    case!(grandchild_non_editor, 2, "non_editor");
}
