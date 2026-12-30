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
    let mut state = super::turn_final_response::TurnState::default();
    let mut had_tools = false;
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
            if matches!(
                msg["finish_reason"].as_str(),
                None | Some("stop" | "end_turn")
            ) && state.codex_ack_continuations < 2
            {
                let mut evidence = provider.continuation_policy().evidence(
                    &Value::from(prompt),
                    "",
                    &text,
                    &agent.history,
                    false,
                );
                // A compaction may remove the original tool rows.
                evidence.intermediate_ack &= !had_tools;
                if let Some(hint) =
                    super::turn_final_response::continuation_hint(&mut state, &evidence)
                {
                    super::turn_final_response::append_continuation(&mut agent.history, msg, hint);
                    if iterations.remaining() == 0 {
                        save(&mut store, agent, "stopped")?;
                    }
                    continue;
                }
            }
            agent.history.push(msg);
            save(&mut store, agent, "complete")?;
            return Ok(text);
        }
        super::turn_tool_validation::repair_turn_tool_ids(&mut msg, &agent.history, &[])?;
        agent.interrupts.set_active(false, true);
        let round = super::turn_tool_round::run_tool_round(agent, msg, store.as_deref_mut());
        agent.interrupts.set_active(false, false);
        round?;
        had_tools = true;
    }
    Err("step budget exhausted".into())
}

#[cfg(test)]
mod continuation_loop_tests {
    use super::*;
    use crate::agent::{agent_runtime_helpers::ContinuationPolicy, turn_final_response::AckMode};
    use std::collections::VecDeque;

    struct Script {
        policy: ContinuationPolicy,
        responses: VecDeque<Value>,
    }
    impl Provider for Script {
        fn continuation_policy(&self) -> ContinuationPolicy {
            self.policy.clone()
        }
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            self.responses
                .pop_front()
                .ok_or_else(|| "extra call".to_owned())
        }
    }
    fn script(texts: &[&str]) -> Script {
        Script {
            policy: ContinuationPolicy {
                ack_mode: AckMode::Enabled,
                ..Default::default()
            },
            responses: texts
                .iter()
                .map(|s| json!({"role":"assistant","content":s}))
                .collect(),
        }
    }
    fn tool() -> Value {
        serde_json::from_str(
            include_str!("../examples/replies.jsonl")
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn follows_up_once_and_preserves_history() {
        let mut a = Agent::default();
        assert_eq!(
            a.turn("go", &mut script(&["I'll check.", "Done."]), 2)
                .unwrap(),
            "Done."
        );
        let h = a.history();
        assert_eq!(h.len(), 4);
        assert_eq!(h[1]["finish_reason"], "incomplete");
        assert_eq!(h[2]["role"], "user");
        assert!(h[2]["content"].as_str().unwrap().contains("Continue now"));
    }
    #[test]
    fn different_cues_share_two_followups() {
        let mut a = Agent::default();
        let mut p = script(&["I'll now check.", "Running tests now.", "I'll inspect it."]);
        assert_eq!(a.turn("go", &mut p, 8).unwrap(), "I'll inspect it.");
        assert_eq!(a.history().len(), 6);
        assert_eq!(
            a.turn("again", &mut script(&["I'll check.", "OK"]), 2)
                .unwrap(),
            "OK"
        );
    }
    #[test]
    fn never_exceeds_step_budget() {
        let mut p = script(&["I'll test.", "Done."]);
        assert_eq!(
            Agent::default().turn("go", &mut p, 1).unwrap_err(),
            "step budget exhausted"
        );
        assert_eq!(p.responses.len(), 1);
    }
    #[test]
    fn approval_is_a_final_answer() {
        let text = "Once you approve, I'll run the tests.";
        assert_eq!(
            Agent::default()
                .turn("go", &mut script(&[text]), 4)
                .unwrap(),
            text
        );
    }
    #[test]
    fn automatic_mode_requires_workspace() {
        let mut p = script(&["I'll inspect.", "I'll inspect.", "Done."]);
        p.policy.ack_mode = AckMode::CodexOnly;
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 2).unwrap(), "I'll inspect.");
        assert_eq!(a.turn("check src/lib.rs", &mut p, 2).unwrap(), "Done.");
    }
    #[test]
    fn never_replays_real_tools_for_a_second_fragment() {
        let mut p = script(&["?broken", "?again"]);
        p.responses.push_front(tool());
        let mut a = Agent::default();
        assert_eq!(a.turn("review", &mut p, 5).unwrap(), "?again");
        assert_eq!(a.todos.snapshot()["revision"], 1);
        assert!(a.history()[4]["content"]
            .as_str()
            .unwrap()
            .contains("fragment"));
    }
    #[test]
    fn tool_work_suppresses_ack() {
        let mut p = script(&["I'll inspect it."]);
        p.responses.push_front(tool());
        assert_eq!(
            Agent::default().turn("review", &mut p, 4).unwrap(),
            "I'll inspect it."
        );
    }
    #[test]
    fn no_followup_without_tools() {
        let mut p = script(&["I'll now check."]);
        p.policy.has_tools = false;
        assert_eq!(
            Agent::default().turn("go", &mut p, 3).unwrap(),
            "I'll now check."
        );
    }
    #[test]
    fn no_private_reasoning_in_detector() {
        let mut p = script(&["<think>I'll now check.</think>Done."]);
        p.responses[0]["reasoning_content"] = json!("I'll inspect.");
        assert_eq!(Agent::default().turn("go", &mut p, 3).unwrap(), "Done.");
    }
    #[test]
    fn truncation_is_not_a_clean_stop() {
        let mut p = script(&["I'll test."]);
        p.responses[0]["finish_reason"] = json!("length");
        assert_eq!(
            Agent::default().turn("go", &mut p, 3).unwrap(),
            "I'll test."
        );
    }
}
