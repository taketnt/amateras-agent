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
    let mut recovery = super::turn_truncation::LengthRecovery::default();
    fn stop_partial(
        store: &mut Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
        agent: &mut Agent,
        recovery: &super::turn_truncation::LengthRecovery,
    ) -> Result<(), String> {
        if let Some(part) = recovery.partial() {
            agent.history.push(part);
        }
        save(store, agent, "stopped")
    }
    while iterations.consume() {
        if agent.interrupts.is_interrupt_requested() {
            stop_partial(&mut store, agent, &recovery)?;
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
                &recovery,
            )
            .map(|(msg, calls)| {
                // Overflow retries are model calls too.
                for _ in 1..calls {
                    iterations.consume();
                }
                msg
            }),
            None => recovery.request(agent, provider),
        };
        agent.interrupts.set_active(false, false);
        if agent.interrupts.is_interrupt_requested() {
            stop_partial(&mut store, agent, &recovery)?;
            return Err("turn interrupted".into());
        }
        let reply = match reply {
            Ok(reply) => reply,
            Err(error) => {
                if recovery.pending() {
                    stop_partial(&mut store, agent, &recovery)?
                }
                return Err(error);
            }
        };
        let mut msg = super::turn_response_intake::normalize_model_response(reply.message);
        let has_calls = match super::turn_response_check::validate_turn_message(
            &msg,
            reply.truncation.is_some(),
        ) {
            Ok(calls) => calls,
            Err(error) => {
                if recovery.pending() {
                    stop_partial(&mut store, agent, &recovery)?
                }
                return Err(error);
            }
        };
        if msg["finish_reason"] == "interrupted" || msg["display_metadata"]["interrupted"] == true {
            recovery.finish(&mut msg);
            agent.history.push(msg);
            save(&mut store, agent, "stopped")?;
            return Err("turn interrupted".into());
        }
        if let Some(info) = reply.truncation {
            let retry = recovery.retry(msg, &info, has_calls).and_then(|()| {
                if iterations.remaining() == 0 {
                    Err("step budget exhausted".into())
                } else {
                    Ok(())
                }
            });
            if let Err(error) = retry {
                stop_partial(&mut store, agent, &recovery)?;
                return Err(error);
            }
            continue;
        }
        recovery.finish(&mut msg);
        if !has_calls {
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

#[cfg(test)]
mod length_loop_tests {
    use super::*;
    use crate::agent::{
        compaction::{
            policy::CompactionPolicy,
            session::{CompactionSession, EngineAdapter, EngineResult},
        },
        conversation_compression::Compression,
        interrupt_control::InterruptControl,
        turn_response_check::TurnReply,
        turn_truncation::RetryOptions,
    };
    use std::collections::VecDeque;

    #[derive(Default)]
    struct Model {
        responses: VecDeque<Value>,
        calls: Vec<(Vec<Value>, RetryOptions)>,
        options: Value,
        interrupt: bool,
    }
    impl Provider for Model {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            panic!("not a single shot")
        }
        fn complete_for_turn(
            &mut self,
            h: &[Value],
            c: &InterruptControl,
            retry: RetryOptions,
        ) -> Result<TurnReply, String> {
            self.calls.push((h.to_owned(), retry));
            if self.interrupt && self.calls.len() == 2 {
                c.request(None, true, None, None);
            }
            let mut req = json!({});
            retry.apply(&mut req, &self.options);
            let raw = self
                .responses
                .pop_front()
                .ok_or_else(|| "end of script".to_string())?;
            TurnReply::from_response(raw, &req, &self.options)
        }
    }
    fn model(rows: Vec<Value>) -> Model {
        Model {
            responses: rows.into(),
            ..Default::default()
        }
    }
    fn piece(text: &str) -> Value {
        json!({"role":"assistant","content":text,"finish_reason":"length"})
    }
    fn done(text: &str) -> Value {
        json!({"role":"assistant","content":text,"finish_reason":"stop"})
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
    fn only_joined_text_persists() {
        let mut a = Agent::default();
        let mut p = model(vec![piece("a"), piece("b"), done("c")]);
        assert_eq!(a.turn("go", &mut p, 3).unwrap(), "a\nb\nc");
        assert_eq!(
            a.history(),
            &[json!({"role":"user","content":"go"}), done("a\nb\nc")]
        );
        assert_eq!(p.calls[2].0.len(), 5);
        assert_eq!(p.calls[2].1.output_cap, Some(16384));
    }
    #[test]
    fn tool_retry_has_identical_transcript_and_fresh_cap() {
        let mut broken = tool();
        broken["finish_reason"] = json!("length");
        broken["tool_calls"][0]["function"]["arguments"] = json!("{");
        let mut p = model(vec![broken, tool(), done("ok")]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 3).unwrap(), "ok");
        assert_eq!(p.calls[0].0, p.calls[1].0);
        assert_eq!(p.calls[1].1.output_cap, Some(8192));
        assert_eq!(p.calls[2].1, RetryOptions::default());
        assert_eq!(a.todos.snapshot()["revision"], 1);
        assert_eq!(a.history().len(), 4);
    }
    #[test]
    fn valid_json_in_an_incomplete_batch_is_not_executed() {
        let mut broken = tool();
        broken["finish_reason"] = json!("incomplete");
        let mut p = model(vec![broken; 6]);
        let mut a = Agent::default();
        assert_eq!(
            a.turn("go", &mut p, 10).unwrap_err(),
            "incomplete tool call batch"
        );
        assert_eq!(p.calls.len(), 5);
        assert_eq!(a.history().len(), 1);
        assert_eq!(a.todos.snapshot()["revision"], 0);
    }
    #[test]
    fn budget_ceiling_retains_partial_without_nudge() {
        let mut p = model(vec![piece("a"), piece("b"), done("c")]);
        let mut a = Agent::default();
        assert_eq!(
            a.turn("go", &mut p, 2).unwrap_err(),
            "step budget exhausted"
        );
        assert_eq!(p.calls.len(), 2);
        assert_eq!(a.history()[1], piece("a\nb"));
    }
    #[test]
    fn prior_turn_state_is_not_reused() {
        let mut p = model(vec![piece("a"), done("b"), done("c")]);
        let mut a = Agent::default();
        a.turn("one", &mut p, 2).unwrap();
        assert_eq!(a.turn("two", &mut p, 2).unwrap(), "c");
        assert_eq!(p.calls[2].1, RetryOptions::default());
        assert_eq!(p.calls[2].0.len(), 3);
    }
    #[test]
    fn four_cuts_never_claim_completion() {
        let mut p = model(vec![piece("a"); 5]);
        let mut a = Agent::default();
        assert_eq!(
            a.turn("go", &mut p, 12).unwrap_err(),
            "response remained truncated"
        );
        assert_eq!(p.calls.len(), 4);
        assert_eq!(a.history()[1], piece("a\na\na\na"));
    }
    #[test]
    fn transport_failure_after_cut_keeps_one_partial() {
        let mut p = model(vec![piece("x")]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 3).unwrap_err(), "end of script");
        assert_eq!(a.history()[1], piece("x"));
        assert_eq!(a.history().len(), 2);
    }
    #[test]
    fn filtered_tail_does_not_replace_partial() {
        let mut p = model(vec![
            piece("x"),
            json!({"role":"assistant","finish_reason":"content_filter","content":"private"}),
        ]);
        let mut a = Agent::default();
        assert!(a.turn("go", &mut p, 3).is_err());
        assert_eq!(a.history()[1], piece("x"));
    }
    #[test]
    fn no_room_for_growth() {
        let mut first = piece("short");
        first["usage"] = json!({"prompt_tokens":970});
        let mut p = model(vec![first, done("ignored")]);
        p.options = json!({"context_length":1024});
        let mut a = Agent::default();
        assert_eq!(
            a.turn("go", &mut p, 5).unwrap_err(),
            "insufficient context for continuation"
        );
        assert_eq!(p.calls.len(), 1);
        assert_eq!(a.history()[1], piece("short"));
    }
    #[test]
    fn interrupted_retry_does_not_dispatch() {
        let mut p = model(vec![piece("x"), tool()]);
        p.interrupt = true;
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 3).unwrap_err(), "turn interrupted");
        assert_eq!(a.history()[1], piece("x"));
        assert_eq!(a.todos.snapshot()["revision"], 0);
    }
    #[test]
    fn tool_after_text_resets_overlay() {
        let mut p = model(vec![piece("start"), tool(), done("end")]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 4).unwrap(), "end");
        assert_eq!(p.calls[2].1, RetryOptions::default());
        assert_eq!(p.calls[2].0.len(), 3);
        assert_eq!(a.history()[1]["content"], "start");
    }

    struct Counter;
    impl EngineAdapter for Counter {
        fn count_tokens(&self, rows: &[Value]) -> usize {
            assert_eq!(
                rows.len(),
                1,
                "overlay must not become a compaction checkpoint"
            );
            10
        }
        fn compact(
            &mut self,
            _: Vec<Value>,
            _: usize,
            _: Option<&str>,
            _: bool,
            _: bool,
        ) -> Result<EngineResult, String> {
            panic!("below threshold")
        }
    }
    #[test]
    fn compression_path_includes_the_same_retry() {
        let mut session = CompactionSession::new(CompactionPolicy::default());
        let mut compression = Compression {
            session: &mut session,
            engine: &mut Counter,
        };
        let mut p = model(vec![piece("one"), done("two")]);
        let mut a = Agent::default();
        assert_eq!(
            a.turn_with_compaction("go", &mut p, 2, &mut compression)
                .unwrap(),
            "one\ntwo"
        );
        assert_eq!(p.calls[1].0.len(), 3);
        assert_eq!(p.calls[1].1.output_cap, Some(8192));
    }
}
