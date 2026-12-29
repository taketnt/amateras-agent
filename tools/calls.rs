use crate::Agent;
use serde_json::{json, Value};
pub fn handle_function_call(agent: &mut Agent, function: &Value) -> Value {
    dispatch(agent, function, || Ok(())).unwrap_or_else(|e| e)
}
/// The callback runs only for an authorized, executable call.
pub(crate) fn dispatch(
    agent: &mut Agent,
    function: &Value,
    before: impl FnOnce() -> Result<(), Value>,
) -> Result<Value, Value> {
    let name = function["name"]
        .as_str()
        .map(crate::session_rules::tool_call_entries::canonical_name);
    if name != Some("todo_list") {
        return Ok(json!({"error":"tool not available"}));
    }
    let Some(args) = function["arguments"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return Ok(json!({"error":"invalid arguments"}));
    };
    if let Err(e) = agent.approvals.authorize("todo_list", &args) {
        return Ok(json!({"error":e}));
    }
    before()?;
    Ok(agent
        .todos
        .call(&args)
        .unwrap_or_else(|e| json!({"error":e})))
}
