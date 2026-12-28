use crate::session_rules::tool_result_order::replay;
use crate::session_rules::turns::coalesce_tool_call_id;
use crate::{tools::calls::handle_function_call, Agent, Provider};
use serde_json::{json, Value};
pub fn run_conversation(
    agent: &mut Agent,
    prompt: &str,
    provider: &mut impl Provider,
    budget: usize,
) -> Result<String, String> {
    run_durable(agent, prompt, provider, budget, None)
}

pub(crate) fn run_durable(
    agent: &mut Agent,
    prompt: &str,
    provider: &mut impl Provider,
    budget: usize,
    mut store: Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
) -> Result<String, String> {
    let adopted = store.as_ref().is_some_and(|s| s.phase == "input");
    let mut save = |a: &Agent, phase: &str| -> Result<(), String> {
        if let Some(db) = store.as_deref_mut() {
            db.flush(a, phase)?
        }
        Ok(())
    };
    if budget == 0 {
        return Err("empty step budget".into());
    }
    if !adopted {
        agent.history.push(json!({"role":"user","content":prompt}));
    }
    save(agent, "input")?;
    for step in 0..budget {
        if step > 0 {
            save(agent, "following")?;
        }
        let msg = provider.complete(&replay(&agent.history))?;
        if msg["role"] != "assistant" {
            return Err("expected assistant message".into());
        }
        if msg["finish_reason"] == "interrupted" || msg["display_metadata"]["interrupted"] == true {
            agent.history.push(msg);
            save(agent, "stopped")?;
            return Err("turn interrupted".into());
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
            save(agent, "complete")?;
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
        save(agent, "calling")?;
        for c in calls {
            let result = handle_function_call(&mut agent.todos, &c["function"]);
            agent
                .history
                .push(json!({"role":"tool","tool_call_id":coalesce_tool_call_id(c),"content":result.to_string()}));
        }
        save(agent, "results")?;
    }
    Err("step budget exhausted".into())
}
