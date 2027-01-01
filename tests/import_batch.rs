#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/imports.rs"]
pub mod imports;
use imports::*;
mod roundtrip {
    use super::*;
    fn check(mode: &str, project: &str, role: &str, config: &str) {
        let (db, repo) = open();
        let mut host = Receiver::default();
        let cfg = json!({"model":"local","n":2});
        let archived = mode == "archived";
        let active = !matches!(mode, "hidden" | "compacted");
        let mut row = json!({"id":"  履歴 ","profile_name":"wrong","source":"cli","session_key":"route","chat_id":"remote","runtime_revision":87,"runtime_generation":5,
"started_at":4,"model_config":if config=="string"{json!(cfg.to_string())}else{cfg.clone()},"system_prompt":"指示","archived":archived,"auto_archived":true,"hidden":mode=="hidden","pinned":true,"title":"題名","input_tokens":"14",
"messages":[{"role":role,"content":"最初","id":7,"session_id":"other","seq":91,"_row_id":10,"owner":"intruder","runtime_generation":8,"profile_name":"other","claim_token":"secret","active":if active{"1"}else{"0"},"compacted":mode!="hidden","token_count":"15","timestamp":15,"tool_call_uids":"[1,2]","reasoning_details":"{\"ok\":true}"},{"role":"assistant","content":"次"}]});
        if project != "absent" {
            row["project_id"] = json!(if project == "blank" { "" } else { project })
        }
        let p = request("履歴", json!([row]));
        let result = send(&repo, &mut host, &p).unwrap();
        assert_eq!(
            result,
            json!({"operation":"import","session_id":"履歴","ok":true,"revision":1,"execution_generation":0,"imported":1,"imported_ids":["履歴"],"skipped":0,"skipped_ids":[],"errors":[],"detached":0})
        );
        assert_eq!(send(&repo, &mut host, &p).unwrap(), result);
        assert_eq!(host.events, [result]);
        assert_eq!(host.checks.borrow().len(), 4);
        assert_eq!(
            history_binding(&db, "履歴").unwrap(),
            Some(json!(["work", "owner"]).to_string())
        );
        for (k, v) in [
            ("title", "題名"),
            ("profile_name", "work"),
            ("runtime_generation", "0"),
            ("runtime_revision", "1"),
            ("row_count", "2"),
            ("auto_archived", if archived { "1" } else { "0" }),
            ("hidden", if mode == "hidden" { "1" } else { "0" }),
            ("pinned", "1"),
            ("input_tokens", "14"),
        ] {
            assert_eq!(get(&db, "履歴", k).as_deref(), Some(v), "{k}");
        }
        for k in ["session_key", "chat_id", "parent_session_id"] {
            assert_eq!(get(&db, "履歴", k), None)
        }
        assert_eq!(
            get(&db, "履歴", "project_id").as_deref(),
            match project {
                "active" => Some("active"),
                "blank" => Some(""),
                _ => None,
            }
        );
        assert_eq!(
            serde_json::from_str::<Value>(&get(&db, "履歴", "model_config").unwrap()).unwrap(),
            cfg
        );
        let rows = rows(&db, "履歴");
        assert_eq!(rows.len(), 2);
        let first = &rows[0];
        assert_eq!(first["role"], role);
        assert_eq!(first["content"], "最初");
        assert_eq!(rows[1]["content"], "次");
        for k in [
            "id",
            "session_id",
            "seq",
            "_row_id",
            "owner",
            "runtime_generation",
            "profile_name",
            "claim_token",
        ] {
            assert!(first.get(k).is_none(), "{k}")
        }
        assert_eq!(first["active"], i64::from(active));
        assert_eq!(first["compacted"], i64::from(mode == "compacted"));
        assert_eq!(first["token_count"], 15);
        assert_eq!(first["tool_call_uids"], json!([1, 2]));
        assert_eq!(first["reasoning_details"], json!({"ok":true}));
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(live_active_user_string, "live", "active", "user", "string");
    case!(live_active_user_object, "live", "active", "user", "object");
    case!(
        live_active_assistant_string,
        "live",
        "active",
        "assistant",
        "string"
    );
    case!(
        live_active_assistant_object,
        "live",
        "active",
        "assistant",
        "object"
    );
    case!(live_active_tool_string, "live", "active", "tool", "string");
    case!(live_active_tool_object, "live", "active", "tool", "object");
    case!(
        live_active_system_string,
        "live",
        "active",
        "system",
        "string"
    );
    case!(
        live_active_system_object,
        "live",
        "active",
        "system",
        "object"
    );
    case!(
        live_invalid_user_string,
        "live",
        "invalid",
        "user",
        "string"
    );
    case!(
        live_invalid_user_object,
        "live",
        "invalid",
        "user",
        "object"
    );
    case!(
        live_invalid_assistant_string,
        "live",
        "invalid",
        "assistant",
        "string"
    );
    case!(
        live_invalid_assistant_object,
        "live",
        "invalid",
        "assistant",
        "object"
    );
    case!(
        live_invalid_tool_string,
        "live",
        "invalid",
        "tool",
        "string"
    );
    case!(
        live_invalid_tool_object,
        "live",
        "invalid",
        "tool",
        "object"
    );
    case!(
        live_invalid_system_string,
        "live",
        "invalid",
        "system",
        "string"
    );
    case!(
        live_invalid_system_object,
        "live",
        "invalid",
        "system",
        "object"
    );
    case!(live_blank_user_string, "live", "blank", "user", "string");
    case!(live_blank_user_object, "live", "blank", "user", "object");
    case!(
        live_blank_assistant_string,
        "live",
        "blank",
        "assistant",
        "string"
    );
    case!(
        live_blank_assistant_object,
        "live",
        "blank",
        "assistant",
        "object"
    );
    case!(live_blank_tool_string, "live", "blank", "tool", "string");
    case!(live_blank_tool_object, "live", "blank", "tool", "object");
    case!(
        live_blank_system_string,
        "live",
        "blank",
        "system",
        "string"
    );
    case!(
        live_blank_system_object,
        "live",
        "blank",
        "system",
        "object"
    );
    case!(live_absent_user_string, "live", "absent", "user", "string");
    case!(live_absent_user_object, "live", "absent", "user", "object");
    case!(
        live_absent_assistant_string,
        "live",
        "absent",
        "assistant",
        "string"
    );
    case!(
        live_absent_assistant_object,
        "live",
        "absent",
        "assistant",
        "object"
    );
    case!(live_absent_tool_string, "live", "absent", "tool", "string");
    case!(live_absent_tool_object, "live", "absent", "tool", "object");
    case!(
        live_absent_system_string,
        "live",
        "absent",
        "system",
        "string"
    );
    case!(
        live_absent_system_object,
        "live",
        "absent",
        "system",
        "object"
    );
    case!(
        hidden_active_user_string,
        "hidden",
        "active",
        "user",
        "string"
    );
    case!(
        hidden_active_user_object,
        "hidden",
        "active",
        "user",
        "object"
    );
    case!(
        hidden_active_assistant_string,
        "hidden",
        "active",
        "assistant",
        "string"
    );
    case!(
        hidden_active_assistant_object,
        "hidden",
        "active",
        "assistant",
        "object"
    );
    case!(
        hidden_active_tool_string,
        "hidden",
        "active",
        "tool",
        "string"
    );
    case!(
        hidden_active_tool_object,
        "hidden",
        "active",
        "tool",
        "object"
    );
    case!(
        hidden_active_system_string,
        "hidden",
        "active",
        "system",
        "string"
    );
    case!(
        hidden_active_system_object,
        "hidden",
        "active",
        "system",
        "object"
    );
    case!(
        hidden_invalid_user_string,
        "hidden",
        "invalid",
        "user",
        "string"
    );
    case!(
        hidden_invalid_user_object,
        "hidden",
        "invalid",
        "user",
        "object"
    );
    case!(
        hidden_invalid_assistant_string,
        "hidden",
        "invalid",
        "assistant",
        "string"
    );
    case!(
        hidden_invalid_assistant_object,
        "hidden",
        "invalid",
        "assistant",
        "object"
    );
    case!(
        hidden_invalid_tool_string,
        "hidden",
        "invalid",
        "tool",
        "string"
    );
    case!(
        hidden_invalid_tool_object,
        "hidden",
        "invalid",
        "tool",
        "object"
    );
    case!(
        hidden_invalid_system_string,
        "hidden",
        "invalid",
        "system",
        "string"
    );
    case!(
        hidden_invalid_system_object,
        "hidden",
        "invalid",
        "system",
        "object"
    );
    case!(
        hidden_blank_user_string,
        "hidden",
        "blank",
        "user",
        "string"
    );
    case!(
        hidden_blank_user_object,
        "hidden",
        "blank",
        "user",
        "object"
    );
    case!(
        hidden_blank_assistant_string,
        "hidden",
        "blank",
        "assistant",
        "string"
    );
    case!(
        hidden_blank_assistant_object,
        "hidden",
        "blank",
        "assistant",
        "object"
    );
    case!(
        hidden_blank_tool_string,
        "hidden",
        "blank",
        "tool",
        "string"
    );
    case!(
        hidden_blank_tool_object,
        "hidden",
        "blank",
        "tool",
        "object"
    );
    case!(
        hidden_blank_system_string,
        "hidden",
        "blank",
        "system",
        "string"
    );
    case!(
        hidden_blank_system_object,
        "hidden",
        "blank",
        "system",
        "object"
    );
    case!(
        hidden_absent_user_string,
        "hidden",
        "absent",
        "user",
        "string"
    );
    case!(
        hidden_absent_user_object,
        "hidden",
        "absent",
        "user",
        "object"
    );
    case!(
        hidden_absent_assistant_string,
        "hidden",
        "absent",
        "assistant",
        "string"
    );
    case!(
        hidden_absent_assistant_object,
        "hidden",
        "absent",
        "assistant",
        "object"
    );
    case!(
        hidden_absent_tool_string,
        "hidden",
        "absent",
        "tool",
        "string"
    );
    case!(
        hidden_absent_tool_object,
        "hidden",
        "absent",
        "tool",
        "object"
    );
    case!(
        hidden_absent_system_string,
        "hidden",
        "absent",
        "system",
        "string"
    );
    case!(
        hidden_absent_system_object,
        "hidden",
        "absent",
        "system",
        "object"
    );
    case!(
        archived_active_user_string,
        "archived",
        "active",
        "user",
        "string"
    );
    case!(
        archived_active_user_object,
        "archived",
        "active",
        "user",
        "object"
    );
    case!(
        archived_active_assistant_string,
        "archived",
        "active",
        "assistant",
        "string"
    );
    case!(
        archived_active_assistant_object,
        "archived",
        "active",
        "assistant",
        "object"
    );
    case!(
        archived_active_tool_string,
        "archived",
        "active",
        "tool",
        "string"
    );
    case!(
        archived_active_tool_object,
        "archived",
        "active",
        "tool",
        "object"
    );
    case!(
        archived_active_system_string,
        "archived",
        "active",
        "system",
        "string"
    );
    case!(
        archived_active_system_object,
        "archived",
        "active",
        "system",
        "object"
    );
    case!(
        archived_invalid_user_string,
        "archived",
        "invalid",
        "user",
        "string"
    );
    case!(
        archived_invalid_user_object,
        "archived",
        "invalid",
        "user",
        "object"
    );
    case!(
        archived_invalid_assistant_string,
        "archived",
        "invalid",
        "assistant",
        "string"
    );
    case!(
        archived_invalid_assistant_object,
        "archived",
        "invalid",
        "assistant",
        "object"
    );
    case!(
        archived_invalid_tool_string,
        "archived",
        "invalid",
        "tool",
        "string"
    );
    case!(
        archived_invalid_tool_object,
        "archived",
        "invalid",
        "tool",
        "object"
    );
    case!(
        archived_invalid_system_string,
        "archived",
        "invalid",
        "system",
        "string"
    );
    case!(
        archived_invalid_system_object,
        "archived",
        "invalid",
        "system",
        "object"
    );
    case!(
        archived_blank_user_string,
        "archived",
        "blank",
        "user",
        "string"
    );
    case!(
        archived_blank_user_object,
        "archived",
        "blank",
        "user",
        "object"
    );
    case!(
        archived_blank_assistant_string,
        "archived",
        "blank",
        "assistant",
        "string"
    );
    case!(
        archived_blank_assistant_object,
        "archived",
        "blank",
        "assistant",
        "object"
    );
    case!(
        archived_blank_tool_string,
        "archived",
        "blank",
        "tool",
        "string"
    );
    case!(
        archived_blank_tool_object,
        "archived",
        "blank",
        "tool",
        "object"
    );
    case!(
        archived_blank_system_string,
        "archived",
        "blank",
        "system",
        "string"
    );
    case!(
        archived_blank_system_object,
        "archived",
        "blank",
        "system",
        "object"
    );
    case!(
        archived_absent_user_string,
        "archived",
        "absent",
        "user",
        "string"
    );
    case!(
        archived_absent_user_object,
        "archived",
        "absent",
        "user",
        "object"
    );
    case!(
        archived_absent_assistant_string,
        "archived",
        "absent",
        "assistant",
        "string"
    );
    case!(
        archived_absent_assistant_object,
        "archived",
        "absent",
        "assistant",
        "object"
    );
    case!(
        archived_absent_tool_string,
        "archived",
        "absent",
        "tool",
        "string"
    );
    case!(
        archived_absent_tool_object,
        "archived",
        "absent",
        "tool",
        "object"
    );
    case!(
        archived_absent_system_string,
        "archived",
        "absent",
        "system",
        "string"
    );
    case!(
        archived_absent_system_object,
        "archived",
        "absent",
        "system",
        "object"
    );
    case!(
        compacted_active_user_string,
        "compacted",
        "active",
        "user",
        "string"
    );
    case!(
        compacted_active_user_object,
        "compacted",
        "active",
        "user",
        "object"
    );
    case!(
        compacted_active_assistant_string,
        "compacted",
        "active",
        "assistant",
        "string"
    );
    case!(
        compacted_active_assistant_object,
        "compacted",
        "active",
        "assistant",
        "object"
    );
    case!(
        compacted_active_tool_string,
        "compacted",
        "active",
        "tool",
        "string"
    );
    case!(
        compacted_active_tool_object,
        "compacted",
        "active",
        "tool",
        "object"
    );
    case!(
        compacted_active_system_string,
        "compacted",
        "active",
        "system",
        "string"
    );
    case!(
        compacted_active_system_object,
        "compacted",
        "active",
        "system",
        "object"
    );
    case!(
        compacted_invalid_user_string,
        "compacted",
        "invalid",
        "user",
        "string"
    );
    case!(
        compacted_invalid_user_object,
        "compacted",
        "invalid",
        "user",
        "object"
    );
    case!(
        compacted_invalid_assistant_string,
        "compacted",
        "invalid",
        "assistant",
        "string"
    );
    case!(
        compacted_invalid_assistant_object,
        "compacted",
        "invalid",
        "assistant",
        "object"
    );
    case!(
        compacted_invalid_tool_string,
        "compacted",
        "invalid",
        "tool",
        "string"
    );
    case!(
        compacted_invalid_tool_object,
        "compacted",
        "invalid",
        "tool",
        "object"
    );
    case!(
        compacted_invalid_system_string,
        "compacted",
        "invalid",
        "system",
        "string"
    );
    case!(
        compacted_invalid_system_object,
        "compacted",
        "invalid",
        "system",
        "object"
    );
    case!(
        compacted_blank_user_string,
        "compacted",
        "blank",
        "user",
        "string"
    );
    case!(
        compacted_blank_user_object,
        "compacted",
        "blank",
        "user",
        "object"
    );
    case!(
        compacted_blank_assistant_string,
        "compacted",
        "blank",
        "assistant",
        "string"
    );
    case!(
        compacted_blank_assistant_object,
        "compacted",
        "blank",
        "assistant",
        "object"
    );
    case!(
        compacted_blank_tool_string,
        "compacted",
        "blank",
        "tool",
        "string"
    );
    case!(
        compacted_blank_tool_object,
        "compacted",
        "blank",
        "tool",
        "object"
    );
    case!(
        compacted_blank_system_string,
        "compacted",
        "blank",
        "system",
        "string"
    );
    case!(
        compacted_blank_system_object,
        "compacted",
        "blank",
        "system",
        "object"
    );
    case!(
        compacted_absent_user_string,
        "compacted",
        "absent",
        "user",
        "string"
    );
    case!(
        compacted_absent_user_object,
        "compacted",
        "absent",
        "user",
        "object"
    );
    case!(
        compacted_absent_assistant_string,
        "compacted",
        "absent",
        "assistant",
        "string"
    );
    case!(
        compacted_absent_assistant_object,
        "compacted",
        "absent",
        "assistant",
        "object"
    );
    case!(
        compacted_absent_tool_string,
        "compacted",
        "absent",
        "tool",
        "string"
    );
    case!(
        compacted_absent_tool_object,
        "compacted",
        "absent",
        "tool",
        "object"
    );
    case!(
        compacted_absent_system_string,
        "compacted",
        "absent",
        "system",
        "string"
    );
    case!(
        compacted_absent_system_object,
        "compacted",
        "absent",
        "system",
        "object"
    );
}
mod compatibility {
    use super::*;
    fn check(entry: &str, mode: &str, view: &str) {
        use amateras_agent::persistence::{
            core::identity::SessionId, sqlite::housekeeping::_portability as transfer,
        };
        let (mut db, repo) = open();
        let data = json!({"id":"sample","started_at":16,"model_config":{"model":"m"},"messages":[{"role":"user","content":"visible","id":-1},{"role":"assistant","content":"reply","active":mode=="live","compacted":mode=="compacted","reasoning_details":"[1]","claim_token":"donor"}]});
        if entry == "maintenance" {
            let scope = transfer::ImportScope {
                profile: "work",
                epoch: Some(4),
                active_projects: &Default::default(),
            };
            let result =
                transfer::import_sessions(&mut db, &[data.as_object().unwrap().clone()], &scope)
                    .unwrap();
            assert!(result.ok);
            assert_eq!(result.imported, 1);
            assert!(history_binding(&db, "sample").unwrap().is_none());
        } else {
            send(
                &repo,
                &mut Receiver::default(),
                &request("sample", json!([data])),
            )
            .unwrap();
            assert!(history_binding(&db, "sample").unwrap().is_some());
        }
        let result = transfer::export_session(
            &db,
            &SessionId("sample".into()),
            view == "compact",
            view == "all",
        )
        .unwrap()
        .unwrap();
        let visible = mode == "live" || view == "all" || (view == "compact" && mode == "compacted");
        assert_eq!(result.messages.len(), 1 + usize::from(visible));
        assert_eq!(
            result.session.message_count,
            if mode == "live" { 2 } else { 1 }
        );
        assert_eq!(result.messages[0].content, "visible");
        let saved = rows(&db, "sample");
        assert!(saved[0].get("id").is_none());
        assert!(saved[1].get("claim_token").is_none());
        assert_eq!(saved[1]["reasoning_details"], json!([1]));
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(gateway_live_normal, "gateway", "live", "normal");
    case!(gateway_live_all, "gateway", "live", "all");
    case!(gateway_live_compact, "gateway", "live", "compact");
    case!(gateway_compacted_normal, "gateway", "compacted", "normal");
    case!(gateway_compacted_all, "gateway", "compacted", "all");
    case!(gateway_compacted_compact, "gateway", "compacted", "compact");
    case!(gateway_inactive_normal, "gateway", "inactive", "normal");
    case!(gateway_inactive_all, "gateway", "inactive", "all");
    case!(gateway_inactive_compact, "gateway", "inactive", "compact");
    case!(maintenance_live_normal, "maintenance", "live", "normal");
    case!(maintenance_live_all, "maintenance", "live", "all");
    case!(maintenance_live_compact, "maintenance", "live", "compact");
    case!(
        maintenance_compacted_normal,
        "maintenance",
        "compacted",
        "normal"
    );
    case!(maintenance_compacted_all, "maintenance", "compacted", "all");
    case!(
        maintenance_compacted_compact,
        "maintenance",
        "compacted",
        "compact"
    );
    case!(
        maintenance_inactive_normal,
        "maintenance",
        "inactive",
        "normal"
    );
    case!(maintenance_inactive_all, "maintenance", "inactive", "all");
    case!(
        maintenance_inactive_compact,
        "maintenance",
        "inactive",
        "compact"
    );
}
