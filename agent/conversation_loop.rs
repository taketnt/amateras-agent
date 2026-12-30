use crate::session_rules::tool_result_order::replay;
use crate::{Agent, Provider};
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
    fn save(
        store: &mut Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
        a: &Agent,
        phase: &str,
    ) -> Result<(), String> {
        if let Some(db) = store.as_deref_mut() {
            db.flush(a, phase)?
        }
        Ok(())
    }
    if budget == 0 {
        return Err("empty step budget".into());
    }
    agent.tool_tally.reset();
    agent.guardrails.reset_for_turn();
    if agent.interrupts.is_interrupt_requested() {
        return Err("turn interrupted".into());
    }
    if !adopted {
        agent.history.push(json!({"role":"user","content":prompt}));
    }
    save(&mut store, agent, "input")?;
    let iterations = super::iteration_budget::IterationBudget::new(budget);
    while iterations.consume() {
        if agent.interrupts.is_interrupt_requested() {
            save(&mut store, agent, "stopped")?;
            return Err("turn interrupted".into());
        }
        if iterations.used() > 1 {
            save(&mut store, agent, "following")?;
        }
        agent.interrupts.set_active(true, false);
        let reply = match compression.as_deref_mut() {
            Some(controller) => super::conversation_compression::model_request(
                agent,
                provider,
                store.as_deref_mut(),
                controller,
                iterations.remaining() + 1,
            )
            .map(|(msg, calls)| {
                // Overflow retries are model calls too.
                for _ in 1..calls {
                    iterations.consume();
                }
                msg
            }),
            None => provider.complete_interruptible(&replay(&agent.history), &agent.interrupts),
        };
        agent.interrupts.set_active(false, false);
        if agent.interrupts.is_interrupt_requested() {
            save(&mut store, agent, "stopped")?;
            return Err("turn interrupted".into());
        }
        let msg = reply?;
        let mut msg = super::turn_response_intake::normalize_model_response(msg);
        if msg["role"] != "assistant" {
            return Err("expected assistant message".into());
        }
        if msg["finish_reason"] == "interrupted" || msg["display_metadata"]["interrupted"] == true {
            agent.history.push(msg);
            save(&mut store, agent, "stopped")?;
            return Err("turn interrupted".into());
        }
        match msg["finish_reason"].as_str() {
            Some("error" | "error_finish") => return Err("provider returned an error".into()),
            Some("content_filter") => return Err("provider filtered this response".into()),
            Some("length" | "incomplete")
                if !msg["tool_calls"].as_array().is_none_or(Vec::is_empty) =>
            {
                return Err("incomplete tool call batch".into())
            }
            _ => {}
        }
        let calls = match &msg["tool_calls"] {
            Value::Null => &[][..],
            Value::Array(a) if a.len() <= 32 => a.as_slice(),
            _ => return Err("invalid or excessive tool calls".into()),
        };
        if calls.is_empty() {
            use super::repetition_guard::{is_runaway_repetition, STOP_PATH_MIN_CHARS};
            let raw = msg["content"].as_str().ok_or("missing assistant content")?;
            let text = super::think_scrubber::strip_think_blocks(raw)
                .trim()
                .to_owned();
            if text.chars().count() >= STOP_PATH_MIN_CHARS && is_runaway_repetition(&text) {
                return Err("runaway repetition in model response".into());
            }
            msg["content"] = text.clone().into();
            agent.history.push(msg);
            save(&mut store, agent, "complete")?;
            return Ok(text);
        }
        super::turn_tool_validation::repair_turn_tool_ids(&mut msg, &agent.history, &[])?;
        agent.interrupts.set_active(false, true);
        let round = super::turn_tool_round::run_tool_round(agent, msg, store.as_deref_mut());
        agent.interrupts.set_active(false, false);
        round?;
    }
    Err("step budget exhausted".into())
}
