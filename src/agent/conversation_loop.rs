use crate::session_rules::turns::coalesce_tool_call_id;
use crate::{tools::calls::handle_function_call, Agent, Provider};
use serde_json::{json, Value};
pub fn run_conversation(
    agent: &mut Agent,
    prompt: &str,
    provider: &mut impl Provider,
    budget: usize,
) -> Result<String, String> {
    if budget == 0 {
        return Err("empty step budget".into());
    }
    agent.history.push(json!({"role":"user","content":prompt}));
    for _ in 0..budget {
        let msg = provider.complete(&agent.history)?;
        if msg["role"] != "assistant" {
            return Err("expected assistant message".into());
        }
        let calls = match &msg["tool_calls"] {
            Value::Null => &[][..],
            Value::Array(a) if a.len() <= 32 => a.as_slice(),
            _ => return Err("invalid or excessive tool calls".into()),
        };
        if calls.is_empty() {
            let text = msg["content"]
                .as_str()
                .ok_or("missing assistant content")?
                .to_owned();
            agent.history.push(msg);
            return Ok(text);
        }
        let mut ids = std::collections::HashSet::new();
        for c in calls {
            let id = coalesce_tool_call_id(c);
            if id.is_empty()
                || !ids.insert(id)
                || c["type"] != "function"
                || !c["function"]["name"].is_string()
            {
                return Err("invalid tool call batch".into());
            }
        }
        agent.history.push(msg.clone());
        for c in calls {
            let result = handle_function_call(&mut agent.todos, &c["function"]);
            agent
                .history
                .push(json!({"role":"tool","tool_call_id":coalesce_tool_call_id(c),"content":result.to_string()}));
        }
    }
    Err("step budget exhausted".into())
}
