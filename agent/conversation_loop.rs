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
    store: Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
) -> Result<String, String> {
    run_with_compaction(agent, prompt, provider, budget, store, None)
}

pub(crate) fn run_with_compaction(
    agent: &mut Agent,
    prompt: &str,
    provider: &mut impl Provider,
    budget: usize,
    mut store: Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
    mut compression: Option<&mut super::conversation_compression::Compression<'_>>,
) -> Result<String, String> {
    let adopted = store.as_ref().is_some_and(|s| s.phase == "input");
    let save =
        |store: &mut Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
         a: &Agent,
         phase: &str|
         -> Result<(), String> {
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
    save(&mut store, agent, "input")?;
    let mut step = 0;
    while step < budget {
        if step > 0 {
            save(&mut store, agent, "following")?;
        }
        let (msg, used) = match compression.as_deref_mut() {
            Some(controller) => super::conversation_compression::model_request(
                agent,
                provider,
                store.as_deref_mut(),
                controller,
                budget - step,
            )?,
            None => (provider.complete(&replay(&agent.history))?, 1),
        };
        step += used;
        if msg["role"] != "assistant" {
            return Err("expected assistant message".into());
        }
        if msg["finish_reason"] == "interrupted" || msg["display_metadata"]["interrupted"] == true {
            agent.history.push(msg);
            save(&mut store, agent, "stopped")?;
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
            save(&mut store, agent, "complete")?;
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
        save(&mut store, agent, "calling")?;
        for c in calls {
            let result = handle_function_call(agent, &c["function"]);
            agent
                .history
                .push(json!({"role":"tool","tool_call_id":coalesce_tool_call_id(c),"content":result.to_string()}));
        }
        save(&mut store, agent, "results")?;
    }
    Err("step budget exhausted".into())
}
