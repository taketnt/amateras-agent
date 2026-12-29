use super::{
    tool_attempts::Attempts,
    tool_guardrails::{toolguard_note, toolguard_synthetic_result},
    turn_tool_validation::validate_tool_calls,
};
use crate::{
    persistence::sqlite::conversation::sessions::Store,
    session_rules::turns::coalesce_tool_call_id, Agent,
};
use serde_json::{json, Value};

pub fn stage_tool_call_message(msg: &mut Value) {
    let text = msg["content"].as_str().unwrap_or_default().trim();
    if let Some(tag) = text.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let mut chars = tag.chars();
        if chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        {
            msg["content"] = "".into()
        }
    }
}
pub(crate) fn run_tool_round(
    agent: &mut Agent,
    mut msg: Value,
    mut store: Option<&mut Store>,
) -> Result<(), String> {
    stage_tool_call_message(&mut msg);
    let calls = msg["tool_calls"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("missing tool batch")?;
    validate_tool_calls(calls)?;
    let parsed: Result<Vec<_>, _> = calls
        .iter()
        .map(|c| super::tool_executor::parse_tool_arguments(&c["function"]["arguments"]))
        .collect();
    let mut attempts = Attempts::new(calls);
    let seq = agent.history.len();
    agent.history.push(msg.clone());
    if let Some(db) = store.as_deref_mut() {
        db.flush(agent, "calling")?
    }
    let control = agent.interrupts.clone();
    let mut halted = false;
    for (slot, c) in calls.iter().enumerate() {
        let id = coalesce_tool_call_id(c);
        let function = &c["function"];
        let name = crate::session_rules::tool_call_entries::canonical_name(
            function["name"].as_str().unwrap_or_default(),
        );
        agent.tool_tally.count_attempt();
        let mut blocked = false;
        let mut entered = false;
        let mut result = if parsed.is_err() {
            agent.tool_tally.count_not_started();
            json!({"error":"invalid tool call arguments in batch","executed":false}).to_string()
        } else if halted || control.is_interrupt_requested() {
            agent.tool_tally.count_not_started();
            json!({"error":"turn stopped","executed":false}).to_string()
        } else {
            let args = parsed.as_ref().map_err(|_| "invalid arguments")?[slot].clone();
            let before = agent.guardrails.before_call(name, &args);
            if !before.allows_execution() {
                blocked = true;
                halted = before.should_halt();
                toolguard_synthetic_result(&before)
            } else {
                let dispatched = crate::tools::calls::dispatch(agent, function, || {
                    attempts.record(
                        id,
                        || control.is_interrupt_requested(),
                        || {
                            if let Some(db) = store.as_deref_mut() {
                                db.record_dispatch(seq, slot, c)?
                            }
                            Ok(())
                        },
                    )?;
                    entered = true;
                    Ok(())
                });
                match dispatched {
                    Err(e) => {
                        agent.tool_tally.count_not_started();
                        halted = true;
                        e.to_string()
                    }
                    Ok(value) => {
                        blocked = !entered;
                        let mut raw = value.to_string();
                        let after = agent.guardrails.after_call(name, &args, Some(&raw), None);
                        halted = after.should_halt();
                        for note in [&before, &after] {
                            if matches!(note.action, "warn" | "halt") && !note.message.is_empty() {
                                raw.push_str("\n\n");
                                raw.push_str(&toolguard_note(note));
                            }
                        }
                        raw
                    }
                }
            }
        };
        agent.tool_tally.note_result(name, blocked, &result);
        let mut row = json!({"role":"tool","tool_call_id":id});
        row["content"] = Value::String(std::mem::take(&mut result));
        agent.history.push(row);
        if let Some(db) = store.as_deref_mut() {
            let phase = if slot + 1 < calls.len() {
                "calling"
            } else if halted || control.is_interrupt_requested() {
                "stopped"
            } else {
                "results"
            };
            if let Err(err) = db.flush(agent, phase) {
                agent.tool_tally.note_unsaved_round();
                return Err(err);
            }
        }
    }
    attempts.close();
    if control.is_interrupt_requested() {
        return Err("turn interrupted".into());
    }
    if halted {
        return Err("tool round stopped".into());
    }
    Ok(())
}
