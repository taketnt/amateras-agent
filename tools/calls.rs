use crate::Agent;
use serde_json::{json, Value};
pub fn handle_function_call(agent: &mut Agent, function: &Value) -> Value {
    if function["name"]
        .as_str()
        .map(crate::session_rules::tool_call_entries::canonical_name)
        == Some("todo_list")
    {
        function["arguments"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .ok_or("invalid arguments")
            .and_then(|args| {
                agent.approvals.authorize("todo_list", &args)?;
                agent.todos.call(&args)
            })
    } else {
        Err("tool not available")
    }
    .unwrap_or_else(|e| json!({"error":e}))
}
