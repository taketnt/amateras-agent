use super::{
    tool_attempts::Attempts,
    tool_guardrails::{toolguard_note, toolguard_synthetic_result},
    turn_tool_validation::{validate_tool_calls, Slot},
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
/// A line beside a housekeeping call may be the actual answer. Do not
/// promote narration from a failed, blocked or substantive round.
#[derive(Debug, PartialEq)]
pub(crate) enum ToolReply {
    Clear,
    Preserve,
    Answer(String),
}

fn tool_reply(msg: &Value, successful: bool) -> ToolReply {
    let Some(calls) = msg["tool_calls"]
        .as_array()
        .filter(|calls| !calls.is_empty())
    else {
        return ToolReply::Clear;
    };
    let mut housekeeping = true;
    for call in calls {
        match crate::session_rules::tool_call_entries::canonical_name(
            call["function"]["name"].as_str().unwrap_or_default(),
        ) {
            "todo_list" | "memory" | "skill_manage" | "session_search" => {}
            "setup_beat" => housekeeping = false,
            _ => return ToolReply::Clear,
        }
    }
    if !successful {
        return ToolReply::Clear;
    }
    let visible =
        super::think_scrubber::strip_think_blocks(msg["content"].as_str().unwrap_or_default());
    match visible.trim() {
        "" if housekeeping => ToolReply::Preserve,
        "" => ToolReply::Clear,
        text => ToolReply::Answer(text.to_owned()),
    }
}

pub(crate) fn run_tool_round(
    agent: &mut Agent,
    mut msg: Value,
    slots: Vec<Slot>,
    mut store: Option<&mut Store>,
) -> Result<ToolReply, String> {
    stage_tool_call_message(&mut msg);
    let calls = msg["tool_calls"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("missing tool batch")?;
    validate_tool_calls(calls)?;
    if calls.len() != slots.len() {
        return Err("mismatched tool validation slots".into());
    }
    let mut attempts = Attempts::new(calls);
    let seq = agent.history.len();
    agent.history.push(msg.clone());
    if let Some(db) = store.as_deref_mut() {
        db.flush(agent, "calling")?
    }
    let control = agent.interrupts.clone();
    let mut halted = false;
    let mut successful = true;
    for (slot, (c, action)) in calls.iter().zip(slots).enumerate() {
        let id = coalesce_tool_call_id(c);
        let function = &c["function"];
        let name = crate::session_rules::tool_call_entries::canonical_name(
            function["name"].as_str().unwrap_or_default(),
        );
        agent.tool_tally.count_attempt();
        let mut blocked = false;
        let mut entered = false;
        let mut result = match action {
            Slot::Reject(reason) => {
                agent.tool_tally.count_not_started();
                reason.to_string()
            }
            Slot::Run(_) if halted || control.is_interrupt_requested() => {
                agent.tool_tally.count_not_started();
                json!({"error":"turn stopped","executed":false}).to_string()
            }
            Slot::Run(args) => {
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
                            let ok =
                                entered && value["error"].is_null() && value["executed"] != false;
                            successful &= ok;
                            agent.turn_summary.record_tool(name, &value, !ok);
                            let mut raw = value.to_string();
                            let after = agent.guardrails.after_call(name, &args, Some(&raw), None);
                            halted = after.should_halt();
                            for note in [&before, &after] {
                                if matches!(note.action, "warn" | "halt")
                                    && !note.message.is_empty()
                                {
                                    raw.push_str("\n\n");
                                    raw.push_str(&toolguard_note(note));
                                }
                            }
                            raw
                        }
                    }
                }
            }
        };
        successful &= entered && !blocked;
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
    Ok(tool_reply(&msg, successful))
}

#[cfg(test)]
mod empty_tool_reply_tests {
    use super::*;
    fn row(names: &[&str], text: &str) -> Value {
        let calls: Vec<_> = names
            .iter()
            .map(|name| json!({"function":{"name":name}}))
            .collect();
        json!({"role":"assistant","content":text,"tool_calls":calls})
    }
    #[test]
    fn all_housekeeping_tools_can_supply_reply() {
        for name in [
            "todo",
            "todo_list",
            "memory",
            "session_search",
            "skill_manage",
            "setup_beat",
        ] {
            assert_eq!(
                tool_reply(&row(&[name], " ok "), true),
                ToolReply::Answer("ok".into())
            );
        }
    }
    #[test]
    fn mixed_batches_are_not_answers() {
        assert_eq!(
            tool_reply(&row(&["todo", "run"], "I will inspect"), true),
            ToolReply::Clear
        );
        assert_eq!(tool_reply(&row(&[], "done"), true), ToolReply::Clear);
    }
    #[test]
    fn unsuccessful_batch_clears_old_answer() {
        assert_eq!(
            tool_reply(&row(&["todo_list"], "Done."), false),
            ToolReply::Clear
        );
    }
    #[test]
    fn empty_housekeeping_preserves_prior_line() {
        assert_eq!(
            tool_reply(&row(&["memory"], "<think>hidden</think>"), true),
            ToolReply::Preserve
        );
        assert_eq!(
            tool_reply(&row(&["setup_beat"], ""), true),
            ToolReply::Clear
        );
    }
    #[test]
    fn visible_part_only() {
        assert_eq!(
            tool_reply(
                &row(&["memory", "todo_list"], "<think>hidden</think>answer"),
                true
            ),
            ToolReply::Answer("answer".into())
        );
    }
}
