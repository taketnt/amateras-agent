use serde_json::{json, Value};

pub const BRANCH_HERE_FLAG: &str = "--here";
pub const BRANCH_THREAD_PLATFORMS: [&str; 1] = ["slack"];
pub fn parse_branch_args(raw: &str) -> (bool, &str) {
    let text = raw.trim();
    let (head, rest) = text.split_once(' ').unwrap_or((text, ""));
    if head.eq_ignore_ascii_case(BRANCH_HERE_FLAG) {
        (true, rest.trim())
    } else {
        (false, text)
    }
}
pub fn branch_thread_parent(source: &Value) -> Option<&str> {
    if !BRANCH_THREAD_PLATFORMS.contains(&source["platform"].as_str()?) {
        return None;
    }
    source["chat_id"].as_str().filter(|s| !s.is_empty())
}
pub fn branch_dest_source(source: &Value, parent: &str, thread: &str) -> Option<Value> {
    if branch_thread_parent(source)? != parent || thread.trim().is_empty() {
        return None;
    }
    let mut dest = source.clone();
    dest["chat_id"] = json!(parent);
    dest["thread_id"] = json!(thread);
    dest["message_id"] = Value::Null;
    dest["prospective_thread_id"] = Value::Null;
    dest["auto_thread_created"] = json!(false);
    dest["auto_thread_initial_name"] = Value::Null;
    if source["chat_type"] == "thread" {
        dest["chat_type"] = json!("group");
    }
    Some(dest)
}
pub fn format_thread_ref(thread: &str) -> String {
    format!("\u{60}{thread}\u{60}")
}
