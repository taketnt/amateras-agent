#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;
use client::*;
#[path = "transfer/imports.rs"]
pub mod imports;
use imports::*;
mod invalid_rows {
    use super::*;
    fn check(at: &str, fault: &str, state: &str) {
        let (db, repo) = open();
        let mut host = Receiver::default();
        if state == "existing" {
            send(
                &repo,
                &mut host,
                &request("b", json!([{"id":"b","title":"saved"}])),
            )
            .unwrap();
            host = Receiver::default()
        }
        let mut data = json!([{"id":"a"},{"id":"b"},{"id":"c"}]);
        let row = &mut data[match at {
            "first" => 0,
            "middle" => 1,
            _ => 2,
        }];
        row["messages"] = json!([{"role":"user"}]);
        match fault {
            "bad_id" => row["id"] = json!({}),
            "blank" => row["id"] = json!("  "),
            "control" => row["id"] = json!("a\nb"),
            "array" => *row = json!([]),
            "bad_messages" => row["messages"] = json!([false]),
            "missing_role" => row["messages"] = json!([{}]),
            "timestamp" => row["messages"][0]["timestamp"] = json!(-1),
            "count" => row["messages"][0]["token_count"] = json!("bad"),
            "content" => row["messages"][0]["content"] = json!(u64::MAX),
            "config" => row["model_config"] = json!("[]"),
            "name" => row["title"] = json!(1),
            "parent" => row["parent_session_id"] = json!(true),
            "project" => row["project_id"] = json!([]),
            "tokens" => row["input_tokens"] = json!(u64::MAX),
            "start" => row["started_at"] = json!(4200000001_u64),
            "nested" => row["messages"][0]["reasoning_details"] = json!("[NaN]"),
            "tool" => row["messages"][0]["tool_name"] = json!(0),
            _ => row["messages"][0]["role"] = json!(""),
        }
        assert_eq!(
            send(&repo, &mut host, &request("a", data))
                .unwrap_err()
                .reason,
            "invalid_params"
        );
        assert!(host.events.is_empty() && host.checks.borrow().is_empty());
        assert!(!repo.has_mutation_receipt("owner", "a", "bring").unwrap());
        if state == "existing" {
            assert_eq!(count(&db, "sessions"), 1);
            assert_eq!(get(&db, "b", "title").unwrap(), "saved")
        } else {
            empty(&db)
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(first_bad_id_new, "first", "bad_id", "new");
    case!(first_bad_id_existing, "first", "bad_id", "existing");
    case!(first_blank_new, "first", "blank", "new");
    case!(first_blank_existing, "first", "blank", "existing");
    case!(first_control_new, "first", "control", "new");
    case!(first_control_existing, "first", "control", "existing");
    case!(first_array_new, "first", "array", "new");
    case!(first_array_existing, "first", "array", "existing");
    case!(first_bad_messages_new, "first", "bad_messages", "new");
    case!(
        first_bad_messages_existing,
        "first",
        "bad_messages",
        "existing"
    );
    case!(first_missing_role_new, "first", "missing_role", "new");
    case!(
        first_missing_role_existing,
        "first",
        "missing_role",
        "existing"
    );
    case!(first_timestamp_new, "first", "timestamp", "new");
    case!(first_timestamp_existing, "first", "timestamp", "existing");
    case!(first_count_new, "first", "count", "new");
    case!(first_count_existing, "first", "count", "existing");
    case!(first_content_new, "first", "content", "new");
    case!(first_content_existing, "first", "content", "existing");
    case!(first_config_new, "first", "config", "new");
    case!(first_config_existing, "first", "config", "existing");
    case!(first_name_new, "first", "name", "new");
    case!(first_name_existing, "first", "name", "existing");
    case!(first_parent_new, "first", "parent", "new");
    case!(first_parent_existing, "first", "parent", "existing");
    case!(first_project_new, "first", "project", "new");
    case!(first_project_existing, "first", "project", "existing");
    case!(first_tokens_new, "first", "tokens", "new");
    case!(first_tokens_existing, "first", "tokens", "existing");
    case!(first_start_new, "first", "start", "new");
    case!(first_start_existing, "first", "start", "existing");
    case!(first_nested_new, "first", "nested", "new");
    case!(first_nested_existing, "first", "nested", "existing");
    case!(first_tool_new, "first", "tool", "new");
    case!(first_tool_existing, "first", "tool", "existing");
    case!(first_role_new, "first", "role", "new");
    case!(first_role_existing, "first", "role", "existing");
    case!(middle_bad_id_new, "middle", "bad_id", "new");
    case!(middle_bad_id_existing, "middle", "bad_id", "existing");
    case!(middle_blank_new, "middle", "blank", "new");
    case!(middle_blank_existing, "middle", "blank", "existing");
    case!(middle_control_new, "middle", "control", "new");
    case!(middle_control_existing, "middle", "control", "existing");
    case!(middle_array_new, "middle", "array", "new");
    case!(middle_array_existing, "middle", "array", "existing");
    case!(middle_bad_messages_new, "middle", "bad_messages", "new");
    case!(
        middle_bad_messages_existing,
        "middle",
        "bad_messages",
        "existing"
    );
    case!(middle_missing_role_new, "middle", "missing_role", "new");
    case!(
        middle_missing_role_existing,
        "middle",
        "missing_role",
        "existing"
    );
    case!(middle_timestamp_new, "middle", "timestamp", "new");
    case!(middle_timestamp_existing, "middle", "timestamp", "existing");
    case!(middle_count_new, "middle", "count", "new");
    case!(middle_count_existing, "middle", "count", "existing");
    case!(middle_content_new, "middle", "content", "new");
    case!(middle_content_existing, "middle", "content", "existing");
    case!(middle_config_new, "middle", "config", "new");
    case!(middle_config_existing, "middle", "config", "existing");
    case!(middle_name_new, "middle", "name", "new");
    case!(middle_name_existing, "middle", "name", "existing");
    case!(middle_parent_new, "middle", "parent", "new");
    case!(middle_parent_existing, "middle", "parent", "existing");
    case!(middle_project_new, "middle", "project", "new");
    case!(middle_project_existing, "middle", "project", "existing");
    case!(middle_tokens_new, "middle", "tokens", "new");
    case!(middle_tokens_existing, "middle", "tokens", "existing");
    case!(middle_start_new, "middle", "start", "new");
    case!(middle_start_existing, "middle", "start", "existing");
    case!(middle_nested_new, "middle", "nested", "new");
    case!(middle_nested_existing, "middle", "nested", "existing");
    case!(middle_tool_new, "middle", "tool", "new");
    case!(middle_tool_existing, "middle", "tool", "existing");
    case!(middle_role_new, "middle", "role", "new");
    case!(middle_role_existing, "middle", "role", "existing");
    case!(last_bad_id_new, "last", "bad_id", "new");
    case!(last_bad_id_existing, "last", "bad_id", "existing");
    case!(last_blank_new, "last", "blank", "new");
    case!(last_blank_existing, "last", "blank", "existing");
    case!(last_control_new, "last", "control", "new");
    case!(last_control_existing, "last", "control", "existing");
    case!(last_array_new, "last", "array", "new");
    case!(last_array_existing, "last", "array", "existing");
    case!(last_bad_messages_new, "last", "bad_messages", "new");
    case!(
        last_bad_messages_existing,
        "last",
        "bad_messages",
        "existing"
    );
    case!(last_missing_role_new, "last", "missing_role", "new");
    case!(
        last_missing_role_existing,
        "last",
        "missing_role",
        "existing"
    );
    case!(last_timestamp_new, "last", "timestamp", "new");
    case!(last_timestamp_existing, "last", "timestamp", "existing");
    case!(last_count_new, "last", "count", "new");
    case!(last_count_existing, "last", "count", "existing");
    case!(last_content_new, "last", "content", "new");
    case!(last_content_existing, "last", "content", "existing");
    case!(last_config_new, "last", "config", "new");
    case!(last_config_existing, "last", "config", "existing");
    case!(last_name_new, "last", "name", "new");
    case!(last_name_existing, "last", "name", "existing");
    case!(last_parent_new, "last", "parent", "new");
    case!(last_parent_existing, "last", "parent", "existing");
    case!(last_project_new, "last", "project", "new");
    case!(last_project_existing, "last", "project", "existing");
    case!(last_tokens_new, "last", "tokens", "new");
    case!(last_tokens_existing, "last", "tokens", "existing");
    case!(last_start_new, "last", "start", "new");
    case!(last_start_existing, "last", "start", "existing");
    case!(last_nested_new, "last", "nested", "new");
    case!(last_nested_existing, "last", "nested", "existing");
    case!(last_tool_new, "last", "tool", "new");
    case!(last_tool_existing, "last", "tool", "existing");
    case!(last_role_new, "last", "role", "new");
    case!(last_role_existing, "last", "role", "existing");
}
mod rollback {
    use super::*;
    fn check(point: &str, mode: &str, shape: &str) {
        let (db, repo) = open();
        let mut h = Receiver::default();
        let when = match point {
            "binding" => "INSERT ON state_meta WHEN NEW.key LIKE 'gateway.history_control.%b'",
            "session" => "INSERT ON sessions WHEN NEW.id='b'",
            "message" => "INSERT ON messages WHEN NEW.session_id='b'",
            "revision" => "UPDATE OF runtime_revision ON sessions WHEN NEW.id='b'",
            "parent" => "UPDATE OF parent_session_id ON sessions WHEN NEW.id='b'",
            _ => "INSERT ON state_meta WHEN NEW.key NOT LIKE 'gateway.history_control.%'",
        };
        db.execute_batch(&format!(
            "CREATE TRIGGER fault BEFORE {when} BEGIN SELECT RAISE({mode},'fault'); END;"
        ))
        .unwrap();
        let data = json!([{"id":"a","system_prompt":"new"},{"id":"b","parent_session_id":"a","messages":[{"role":"assistant","content":if shape=="nested"{json!([{"text":"data"}])}else{json!("data")}}]}]);
        let p = request("a", data);
        assert!(send(&repo, &mut h, &p).is_err());
        empty(&db);
        assert!(h.events.is_empty());
        db.execute_batch("DROP TRIGGER fault").unwrap();
        assert_eq!(send(&repo, &mut h, &p).unwrap()["imported"], 2);
        assert_eq!(count(&db, "messages"), 1);
        assert_eq!(get(&db, "b", "parent_session_id").unwrap(), "a");
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(binding_abort_simple, "binding", "abort", "simple");
    case!(binding_abort_nested, "binding", "abort", "nested");
    case!(binding_fail_simple, "binding", "fail", "simple");
    case!(binding_fail_nested, "binding", "fail", "nested");
    case!(session_abort_simple, "session", "abort", "simple");
    case!(session_abort_nested, "session", "abort", "nested");
    case!(session_fail_simple, "session", "fail", "simple");
    case!(session_fail_nested, "session", "fail", "nested");
    case!(message_abort_simple, "message", "abort", "simple");
    case!(message_abort_nested, "message", "abort", "nested");
    case!(message_fail_simple, "message", "fail", "simple");
    case!(message_fail_nested, "message", "fail", "nested");
    case!(revision_abort_simple, "revision", "abort", "simple");
    case!(revision_abort_nested, "revision", "abort", "nested");
    case!(revision_fail_simple, "revision", "fail", "simple");
    case!(revision_fail_nested, "revision", "fail", "nested");
    case!(parent_abort_simple, "parent", "abort", "simple");
    case!(parent_abort_nested, "parent", "abort", "nested");
    case!(parent_fail_simple, "parent", "fail", "simple");
    case!(parent_fail_nested, "parent", "fail", "nested");
    case!(receipt_abort_simple, "receipt", "abort", "simple");
    case!(receipt_abort_nested, "receipt", "abort", "nested");
    case!(receipt_fail_simple, "receipt", "fail", "simple");
    case!(receipt_fail_nested, "receipt", "fail", "nested");
}
mod retired {
    use super::*;
    fn check(id: &str, shape: &str, age: &str) {
        let (db, repo) = open();
        let mut h = Receiver::default();
        if age == "old" {
            send(&repo, &mut h, &request(id, json!([{"id":id}]))).unwrap();
            h = Receiver::default()
        }
        db.execute(
            "INSERT INTO state_meta VALUES(?,'1')",
            [format!("gateway.retired_session.v1.{id}")],
        )
        .unwrap();
        let before = count(&db, "state_meta");
        let mut p = request("a", json!([{"id":"a"},{"id":"b"},{"id":"c"}]));
        p["request_id"] = json!("second");
        if age == "old" && id == "a" {
            p["expected_revision"] = json!(1)
        }
        if shape == "linked" {
            p["payload"]["sessions"][1]["parent_session_id"] = json!("a")
        }
        let err = send(&repo, &mut h, &p).unwrap_err();
        assert_eq!(err.reason, "admission_conflict");
        assert_eq!(err.field.as_deref(), Some("sessions"));
        assert_eq!(count(&db, "state_meta"), before);
        assert_eq!(count(&db, "sessions"), usize::from(age == "old"));
        assert!(h.events.is_empty())
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(a_linked_old, "a", "linked", "old");
    case!(a_linked_fresh, "a", "linked", "fresh");
    case!(a_plain_old, "a", "plain", "old");
    case!(a_plain_fresh, "a", "plain", "fresh");
    case!(b_linked_old, "b", "linked", "old");
    case!(b_linked_fresh, "b", "linked", "fresh");
    case!(b_plain_old, "b", "plain", "old");
    case!(b_plain_fresh, "b", "plain", "fresh");
    case!(c_linked_old, "c", "linked", "old");
    case!(c_linked_fresh, "c", "linked", "fresh");
    case!(c_plain_old, "c", "plain", "old");
    case!(c_plain_fresh, "c", "plain", "fresh");
}
