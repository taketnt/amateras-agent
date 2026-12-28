use super::todo_tool::TodoStore;
use serde_json::{json, Value};
pub fn handle_function_call(store: &mut TodoStore, function: &Value) -> Value {
    if function["name"]
        .as_str()
        .map(crate::session_rules::tool_call_entries::canonical_name)
        == Some("todo_list")
    {
        function["arguments"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .ok_or("invalid arguments")
            .and_then(|args| store.call(&args))
    } else {
        Err("tool not available")
    }
    .unwrap_or_else(|e| json!({"error":e}))
}
