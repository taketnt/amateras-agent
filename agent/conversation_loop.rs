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
    store: Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
    compression: Option<&mut super::conversation_compression::Compression<'_>>,
) -> Result<String, String> {
    agent.retry_receipts = Default::default();
    agent.last_retry_receipts.clear();
    agent.turn_summary.begin();
    agent.tool_tally.reset();
    let outcome = drive(agent, prompt, provider, budget, store, compression);
    let mut diagnostics = json!({
        "completed":outcome.is_ok(),
        "interrupted":matches!(&outcome, Err(e) if e=="turn interrupted")
    });
    agent.retry_receipts.export(&mut diagnostics);
    if let Some(receipts) = diagnostics["retry_receipts"].as_array_mut() {
        agent.last_retry_receipts = std::mem::take(receipts);
    }
    outcome
}

fn drive(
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
    let mut validation = super::turn_tool_validation::Validation::default();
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
    let mut empty = super::turn_empty_response::EmptyTurn::default();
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
        let started = std::time::Instant::now();
        let reply = match compression.as_deref_mut() {
            Some(controller) => super::conversation_compression::model_request(
                agent,
                provider,
                store.as_deref_mut(),
                controller,
                iterations.remaining() + 1,
                &recovery,
                &empty,
            )
            .map(|(msg, calls)| {
                // Overflow retries are model calls too.
                for _ in 1..calls {
                    iterations.consume();
                }
                msg
            }),
            None => recovery.request(agent, provider, &empty),
        };
        agent.interrupts.set_active(false, false);
        if let Ok(response) = &reply {
            agent.usage.book(
                &response.usage,
                started.elapsed().as_secs_f64(),
                store.as_deref_mut(),
            )?;
        }
        if agent.interrupts.is_interrupt_requested() {
            stop_partial(&mut store, agent, &recovery)?;
            return Err("turn interrupted".into());
        }
        let reply = match reply {
            Ok(reply) => reply,
            Err(error) => {
                if recovery.pending() || empty.pending() || validation.pending() {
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
                if recovery.pending() || empty.pending() || validation.pending() {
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
        empty.received();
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
            let raw = match &msg["content"] {
                Value::String(s) => s.as_str(),
                Value::Null if reply.empty_context.is_some() => "",
                _ => return Err("missing assistant content".into()),
            };
            let text = super::think_scrubber::strip_think_blocks(raw)
                .trim()
                .to_owned();
            if text.chars().count() >= STOP_PATH_MIN_CHARS && is_runaway_repetition(&text) {
                return Err("runaway repetition in model response".into());
            }
            if let Some(context) = reply.empty_context.as_ref() {
                use super::turn_empty_response::RecoveryAction;
                if text.is_empty() {
                    match empty.recover(agent, provider, msg, context, iterations.remaining()) {
                        RecoveryAction::Retry => continue,
                        RecoveryAction::Stop(reason) => {
                            save(&mut store, agent, "stopped")?;
                            return Err(reason.into());
                        }
                        RecoveryAction::Finish { row, text } => {
                            agent.history.push(row);
                            save(&mut store, agent, "complete")?;
                            return Ok(text);
                        }
                    }
                }
                if msg["finish_reason"] == "tool_calls" && empty.missing_calls(&text) {
                    if iterations.remaining() == 0 {
                        save(&mut store, agent, "stopped")?;
                    }
                    continue;
                }
            }
            agent.usage.accept(&reply.usage);
            empty.reset_streak();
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
        use super::turn_tool_validation::Decision;
        let slots = match validation.prepare(&mut msg, &agent.history, &mut agent.retry_receipts) {
            Ok(Decision::Retry) => {
                if iterations.remaining() == 0 {
                    save(&mut store, agent, "stopped")?;
                }
                continue;
            }
            Ok(Decision::Round(slots)) => slots,
            Err(reason) => {
                save(&mut store, agent, "stopped")?;
                return Err(reason);
            }
        };
        if slots
            .iter()
            .any(|s| matches!(s, super::turn_tool_validation::Slot::Run(_)))
        {
            agent.usage.accept(&reply.usage);
        }
        agent.interrupts.set_active(false, true);
        let round = super::turn_tool_round::run_tool_round(agent, msg, slots, store.as_deref_mut());
        agent.interrupts.set_active(false, false);
        empty.tool_result(round?);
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

#[cfg(test)]
mod empty_loop_tests {
    use super::*;
    use crate::agent::{
        empty_response_guard::EmptyResponseGuard, interrupt_control::InterruptControl,
        turn_response_check::TurnReply, turn_truncation::RetryOptions,
    };
    use std::{collections::VecDeque, time::Duration};

    #[derive(Default)]
    struct Fixture {
        replies: VecDeque<Value>,
        seen: Vec<Vec<Value>>,
        waited: Vec<Duration>,
        notices: Vec<String>,
        settings: Value,
        stop: bool,
    }
    impl Provider for Fixture {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            panic!("unexpected single call")
        }
        fn complete_for_turn(
            &mut self,
            history: &[Value],
            _: &InterruptControl,
            _: RetryOptions,
        ) -> Result<TurnReply, String> {
            self.seen.push(history.to_owned());
            let reply = self
                .replies
                .pop_front()
                .ok_or_else(|| "end of fixture".to_owned())?;
            TurnReply::from_response(reply, &Value::Null, &Value::Null)
        }
        fn wait_for_empty_retry(&mut self, d: Duration, control: &InterruptControl) {
            self.waited.push(d);
            if self.stop {
                control.request(None, true, None, None);
            }
        }
        fn empty_response_guard(&self) -> EmptyResponseGuard {
            EmptyResponseGuard::new(&self.settings)
        }
        fn session_warning(&mut self, msg: String) {
            self.notices.push(msg);
        }
    }
    fn fixture(replies: Vec<Value>) -> Fixture {
        Fixture {
            replies: replies.into(),
            ..Default::default()
        }
    }
    fn text(t: &str) -> Value {
        json!({"role":"assistant","content":t,"finish_reason":"stop"})
    }
    fn call(line: &str) -> Value {
        let mut v: Value = serde_json::from_str(
            include_str!("../examples/replies.jsonl")
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap();
        v["content"] = line.into();
        v
    }

    #[test]
    fn true_empty_waits_before_retry() {
        let mut p = fixture(vec![text("  "), text("answer")]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 2).unwrap(), "answer");
        assert_eq!(p.waited.len(), 1);
        assert!((5.0..=7.5).contains(&p.waited[0].as_secs_f64()));
        assert_eq!(p.seen[0], p.seen[1]);
        assert_eq!(a.history().len(), 2);
    }
    #[test]
    fn matching_empty_signatures_stop_early() {
        let mut p = fixture(vec![text(""); 5]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 10).unwrap(), "(empty)");
        assert_eq!(p.seen.len(), 2);
        assert_eq!(p.waited.len(), 1);
        assert_eq!(a.history()[1]["_empty_terminal_sentinel"], true);
    }
    #[test]
    fn disabled_guard_uses_all_three_retries() {
        let mut p = fixture(vec![text(""); 6]);
        p.settings = json!({"enabled":false});
        assert_eq!(Agent::default().turn("go", &mut p, 10).unwrap(), "(empty)");
        assert_eq!(p.seen.len(), 4);
        assert_eq!(p.waited.len(), 3);
    }
    #[test]
    fn expensive_generated_attempt_reduces_budget() {
        let mut row = text("");
        row["usage"] = json!({"prompt_tokens":1000,"completion_tokens":1,"cost":0.3});
        let mut p = fixture(vec![row; 4]);
        assert_eq!(Agent::default().turn("go", &mut p, 10).unwrap(), "(empty)");
        assert_eq!(p.waited.len(), 1);
        assert!(p.notices.last().unwrap().contains("0.6000 USD"));
    }
    #[test]
    fn different_models_do_not_trigger_deterministic_cutoff() {
        let mut first = text("");
        first["model"] = json!("old");
        let mut p = fixture(vec![first, text(""), text("ok")]);
        assert_eq!(Agent::default().turn("go", &mut p, 3).unwrap(), "ok");
        assert_eq!(p.waited.len(), 2);
    }
    #[test]
    fn thinking_reminders_are_not_stacked() {
        let mut p = fixture(vec![
            text("<think>secret</think>"),
            text("<thinking>still private</thinking>"),
            text("ok"),
        ]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 3).unwrap(), "ok");
        assert!(p.waited.is_empty());
        assert_eq!(p.seen[1], p.seen[2]);
        assert_eq!(
            p.seen[1][0]["content"]
                .as_str()
                .unwrap()
                .matches("Do not keep thinking")
                .count(),
            1
        );
        assert!(!json!(p.seen).to_string().contains("secret"));
        assert_eq!(a.history()[0]["content"], "go");
    }
    #[test]
    fn terminal_row_contains_no_reasoning_or_usage() {
        let r = json!({"role":"assistant","content":null,"reasoning_content":"private","usage":{"output_tokens":2}});
        let mut p = fixture(vec![r; 7]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 9).unwrap(), "(empty)");
        assert_eq!(p.seen.len(), 6);
        assert_eq!(p.waited.len(), 3);
        assert_eq!(
            a.history()[1],
            json!({"role":"assistant","content":"(empty)","_empty_terminal_sentinel":true})
        );
        assert!(!json!(p.seen).to_string().contains("private"));
    }
    #[test]
    fn interrupt_while_waiting_stops_next_dispatch() {
        let mut p = fixture(vec![text(""), text("never")]);
        p.stop = true;
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 2).unwrap_err(), "turn interrupted");
        assert_eq!(p.seen.len(), 1);
        assert_eq!(a.history().len(), 1);
    }
    #[test]
    fn exhausted_step_budget_never_waits() {
        let mut p = fixture(vec![text("")]);
        assert_eq!(
            Agent::default().turn("go", &mut p, 1).unwrap_err(),
            "step budget exhausted"
        );
        assert!(p.waited.is_empty());
    }
    #[test]
    fn successful_housekeeping_reuses_public_line() {
        let mut p = fixture(vec![call("<think>internal</think>Saved."), text("")]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 2).unwrap(), "Saved.");
        assert_eq!(p.seen.len(), 2);
        assert_eq!(a.todos.snapshot()["revision"], 1);
        assert_eq!(a.history().last().unwrap()["content"], "Saved.");
    }
    #[test]
    fn post_tool_hint_is_not_a_second_execution() {
        let mut p = fixture(vec![call(""), text(""), text("ok")]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 3).unwrap(), "ok");
        assert_eq!(a.todos.snapshot()["revision"], 1);
        assert_eq!(p.seen[2].last().unwrap()["role"], "tool");
        assert!(p.seen[2].last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("process the tool results"));
        assert!(!json!(a.history())
            .to_string()
            .contains("process the tool results"));
        assert!(p.waited.is_empty());
    }
    #[test]
    fn unsuccessful_tool_cannot_confirm_success() {
        let mut failed = call("Saved.");
        failed["tool_calls"][0]["function"]["arguments"] = json!(r#"{"todos":false}"#);
        let mut p = fixture(vec![failed, text(""), text("Not saved.")]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 3).unwrap(), "Not saved.");
        assert_eq!(a.todos.snapshot()["revision"], 0);
    }
    #[test]
    fn tool_in_an_older_turn_does_not_trigger_a_hint() {
        let mut p = fixture(vec![call(""), text("ok"), text(""), text("next")]);
        let mut a = Agent::default();
        a.turn("first", &mut p, 2).unwrap();
        assert_eq!(a.turn("second", &mut p, 2).unwrap(), "next");
        assert_eq!(p.waited.len(), 1);
        assert_eq!(p.seen[3].last().unwrap()["content"], "second");
    }
    #[test]
    fn dropped_tool_nudge_is_transient() {
        let mut dropped = text("Starting.");
        dropped["finish_reason"] = json!("tool_calls");
        let mut p = fixture(vec![dropped, call(""), text("done")]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 3).unwrap(), "done");
        assert_eq!(p.seen[1].len(), 3);
        assert!(json!(p.seen[1])
            .to_string()
            .contains("issue the actual tool call"));
        assert!(!json!(p.seen[2])
            .to_string()
            .contains("issue the actual tool call"));
        assert_eq!(a.history().len(), 4);
    }
    #[test]
    fn dropped_tool_question_is_final() {
        let mut dropped = text("Shall I proceed?");
        dropped["finish_reason"] = json!("tool_calls");
        let mut p = fixture(vec![dropped]);
        assert_eq!(
            Agent::default().turn("go", &mut p, 5).unwrap(),
            "Shall I proceed?"
        );
        assert_eq!(p.seen.len(), 1);
    }
    #[test]
    fn no_retry_after_filter_or_error() {
        for reason in ["error", "content_filter", "error_finish"] {
            let mut r = text("");
            r["finish_reason"] = json!(reason);
            let mut p = fixture(vec![r]);
            assert!(Agent::default().turn("go", &mut p, 9).is_err());
            assert!(p.waited.is_empty());
            assert_eq!(p.seen.len(), 1);
        }
    }
    #[test]
    fn single_shot_provider_has_no_implicit_retry() {
        struct Single;
        impl Provider for Single {
            fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                Ok(text(""))
            }
        }
        assert_eq!(Agent::default().turn("go", &mut Single, 1).unwrap(), "");
    }
}

#[cfg(test)]
mod validation_loop_tests {
    use super::*;
    use crate::agent::{
        interrupt_control::InterruptControl, turn_response_check::TurnReply,
        turn_truncation::RetryOptions,
    };
    use std::collections::VecDeque;

    #[derive(Default)]
    struct Script {
        replies: VecDeque<Value>,
        seen: Vec<Vec<Value>>,
        cancel_at: Option<usize>,
    }

    impl Provider for Script {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            panic!("unexpected single request")
        }
        fn complete_for_turn(
            &mut self,
            history: &[Value],
            control: &InterruptControl,
            _: RetryOptions,
        ) -> Result<TurnReply, String> {
            self.seen.push(history.to_vec());
            if self.cancel_at == Some(self.seen.len()) {
                control.request(None, true, None, None);
            }
            let v = self.replies.pop_front().ok_or("no response")?;
            TurnReply::from_response(v, &Value::Null, &Value::Null)
        }
        fn wait_for_empty_retry(&mut self, _: std::time::Duration, _: &InterruptControl) {}
    }

    fn script(replies: Vec<Value>) -> Script {
        Script {
            replies: replies.into(),
            ..Default::default()
        }
    }
    fn msg(text: &str) -> Value {
        json!({"role":"assistant","content":text,"finish_reason":"stop"})
    }
    fn request(name: &str, args: Value) -> Value {
        json!({"role":"assistant","tool_calls":[{"type":"function","id":"a","function":{"name":name,"arguments":args}}]})
    }
    fn write() -> Value {
        request("todo", json!({"todos":[{"id":"1","content":"one"}]}))
    }
    fn bad() -> Value {
        request("todo", json!("{bad}"))
    }
    fn unknown() -> Value {
        request("external", json!({}))
    }
    fn combine(mut first: Value, second: Value) -> Value {
        let mut c = second["tool_calls"][0].clone();
        c["id"] = json!("b");
        first["tool_calls"].as_array_mut().unwrap().push(c);
        first
    }
    fn run(replies: Vec<Value>) -> Agent {
        let mut a = Agent::default();
        let n = replies.len();
        assert_eq!(a.turn("go", &mut script(replies), n).unwrap(), "done");
        a
    }

    #[test]
    fn dictionary_write_reaches_local_handler() {
        let a = run(vec![write(), msg("done")]);
        assert_eq!(a.todos.snapshot()["revision"], 1);
        let f = &a.history()[1]["tool_calls"][0]["function"];
        assert_eq!(f["name"], "todo_list");
        assert!(f["arguments"].is_string());
        assert_eq!(a.turn_summary.tally.total_tools(), 1);
    }

    #[test]
    fn empty_args_read_does_not_change_revision() {
        let a = run(vec![request("TodoList", Value::Null), msg("done")]);
        assert_eq!(a.todos.snapshot()["revision"], 0);
        assert_eq!(
            a.history()[1]["tool_calls"][0]["function"]["arguments"],
            "{}"
        );
        assert!(a.tool_tally.may_have_run());
    }

    #[test]
    fn silent_retries_do_not_pollute_the_wire() {
        let mut p = script(vec![bad(), bad(), write(), msg("done")]);
        let mut a = Agent::default();
        a.turn("go", &mut p, 4).unwrap();
        assert_eq!(p.seen[0], p.seen[1]);
        assert_eq!(p.seen[1], p.seen[2]);
        assert_eq!(p.seen[3].len(), 3);
        assert_eq!(a.tool_tally.attempted, 1);
        assert_eq!(a.todos.snapshot()["revision"], 1);
    }

    #[test]
    fn repaired_receipt_excludes_hidden_characters() {
        let mut m = bad();
        m["content"] = json!("<think>private</think>回答");
        let a = run(vec![m, write(), msg("done")]);
        assert_eq!(a.retry_receipts().len(), 1);
        let r = &a.retry_receipts()[0];
        assert_eq!(r["attempts"], 1);
        assert_eq!(r["cause"], "invalid_tool_args");
        assert_eq!(r["resolution"], "repaired");
        assert_eq!(r["discarded_chars"], 2);
        assert!(!r.to_string().contains("private"));
    }

    #[test]
    fn answer_after_unknown_resolves_receipt() {
        let a = run(vec![unknown(), msg("done")]);
        assert_eq!(a.retry_receipts()[0]["cause"], "invalid_tool_name");
        assert_eq!(a.retry_receipts()[0]["resolution"], "repaired");
        assert_eq!(a.turn_summary.tally.total_tools(), 0);
        assert_eq!(a.tool_tally.not_started, 1);
    }

    #[test]
    fn third_unknown_stops_before_append() {
        let mut p = script(vec![unknown(), unknown(), unknown(), write()]);
        let mut a = Agent::default();
        assert_eq!(
            a.turn("go", &mut p, 20).unwrap_err(),
            "invalid tool name retry limit reached"
        );
        assert_eq!(p.seen.len(), 3);
        assert_eq!(a.history().len(), 5);
        assert_eq!(a.retry_receipts()[0]["attempts"], 3);
        assert_eq!(a.retry_receipts()[0]["resolution"], "exhausted");
        assert!(!a.tool_tally.may_have_run());
        assert_eq!(a.usage.session_api_calls, 3);
    }

    #[test]
    fn valid_member_interrupts_unknown_streak() {
        let a = run(vec![
            unknown(),
            unknown(),
            combine(unknown(), write()),
            unknown(),
            msg("done"),
        ]);
        assert_eq!(a.todos.snapshot()["revision"], 1);
        assert_eq!(a.retry_receipts().len(), 2);
        assert_eq!(a.retry_receipts()[0]["attempts"], 2);
        assert_eq!(a.retry_receipts()[1]["attempts"], 1);
    }

    #[test]
    fn exhausted_arguments_never_trigger_dispatch() {
        let mut a = Agent::default();
        let mut p = script(vec![combine(write(), bad()); 10]);
        assert_eq!(a.turn("go", &mut p, 12).unwrap_err(), "malformed_tool_call");
        assert_eq!(p.seen.len(), 9);
        assert_eq!(a.history().len(), 7);
        assert_eq!(a.tool_tally.attempted, 4);
        assert_eq!(a.tool_tally.not_started, 4);
        assert_eq!(a.retry_receipts()[0]["attempts"], 9);
        assert_eq!(a.retry_receipts()[0]["resolution"], "exhausted");
        assert_eq!(a.todos.snapshot()["revision"], 0);
        assert_eq!(a.turn_summary.tally.total_tools(), 0);
        assert_eq!(a.usage.session_api_calls, 9);
    }

    #[test]
    fn feedback_preserves_call_result_pairing() {
        let m = combine(write(), bad());
        let mut p = script(vec![m.clone(), m.clone(), m, write(), msg("done")]);
        let mut a = Agent::default();
        a.turn("go", &mut p, 5).unwrap();
        let h = &p.seen[3];
        assert_eq!(h.len(), 4);
        for i in 0..2 {
            assert_eq!(h[i + 2]["role"], "tool");
            assert_eq!(h[i + 2]["tool_call_id"], h[1]["tool_calls"][i]["id"]);
            let error: Value = serde_json::from_str(h[i + 2]["content"].as_str().unwrap()).unwrap();
            assert_eq!(error["executed"], false);
        }
        assert_ne!(a.history()[4]["tool_calls"][0]["id"], "a");
        assert_eq!(a.todos.snapshot()["revision"], 1);
    }

    #[test]
    fn truncated_argument_stops_instead_of_retry() {
        let mut a = Agent::default();
        let mut p = script(vec![
            combine(write(), request("todo", json!("{"))),
            msg("done"),
        ]);
        assert_eq!(
            a.turn("go", &mut p, 2).unwrap_err(),
            "truncated tool call arguments"
        );
        assert_eq!(p.seen.len(), 1);
        assert_eq!(a.history().len(), 1);
        assert_eq!(a.todos.snapshot()["revision"], 0);
        assert!(a.retry_receipts().is_empty());
    }

    #[test]
    fn silent_retry_consumes_last_step() {
        let mut p = script(vec![bad(), write()]);
        let mut a = Agent::default();
        assert_eq!(
            a.turn("go", &mut p, 1).unwrap_err(),
            "step budget exhausted"
        );
        assert_eq!(p.seen.len(), 1);
        assert_eq!(a.history().len(), 1);
        assert_eq!(a.retry_receipts()[0]["resolution"], "exhausted");
    }

    #[test]
    fn cancelled_retry_never_dispatches() {
        let mut p = script(vec![bad(), write()]);
        p.cancel_at = Some(2);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 2).unwrap_err(), "turn interrupted");
        assert_eq!(a.retry_receipts()[0]["resolution"], "stopped");
        assert_eq!(a.todos.snapshot()["revision"], 0);
        assert_eq!(a.usage.session_api_calls, 2);
    }

    #[test]
    fn transport_errors_are_not_returned_responses() {
        let mut a = Agent::default();
        assert_eq!(
            a.turn("go", &mut script(vec![bad()]), 3).unwrap_err(),
            "no response"
        );
        assert_eq!(a.usage.session_api_calls, 1);
    }

    #[test]
    fn unknown_sibling_and_valid_write_keep_order() {
        let a = run(vec![combine(unknown(), write()), msg("done")]);
        assert_eq!(a.history()[2]["tool_call_id"], "a");
        assert_eq!(a.history()[3]["tool_call_id"], "b");
        assert_eq!(a.tool_tally.attempted, 2);
        assert_eq!(a.tool_tally.not_started, 1);
        assert_eq!(a.turn_summary.tally.total_tools(), 1);
        assert_eq!(a.todos.snapshot()["revision"], 1);
    }

    #[test]
    fn read_survives_closed_bad_json_sibling() {
        let a = run(vec![
            combine(bad(), request("todo", json!("{}"))),
            msg("done"),
        ]);
        assert_eq!(a.tool_tally.not_started, 1);
        assert_eq!(a.turn_summary.tally.total_tools(), 1);
        assert_eq!(a.todos.snapshot()["revision"], 0);
        assert!(a.retry_receipts().is_empty());
    }

    #[test]
    fn rejected_task_is_not_a_success_in_summary() {
        let a = run(vec![request("todo", json!({"todos":false})), msg("done")]);
        assert_eq!(a.turn_summary.tally.total_tools(), 0);
        assert_eq!(a.todos.snapshot()["revision"], 0);
    }

    #[test]
    fn second_turn_resets_diagnostics_but_retains_usage() {
        let mut a = run(vec![bad(), write(), msg("done")]);
        a.turn("next", &mut script(vec![msg("ok")]), 1).unwrap();
        assert!(a.retry_receipts().is_empty());
        assert_eq!(a.turn_summary.tally.total_tools(), 0);
        assert_eq!(a.tool_tally.attempted, 0);
        assert_eq!(a.usage.session_api_calls, 4);
    }

    #[test]
    fn silent_retries_count_tokens_but_do_not_calibrate() {
        let mut m = bad();
        m["usage"] = json!({"prompt_tokens":400,"completion_tokens":20});
        let mut a = Agent::default();
        a.turn("go", &mut script(vec![m]), 1).unwrap_err();
        assert_eq!(a.usage.session_total_tokens, 420);
        assert_eq!(a.usage.last_prompt_size_tokens, 0);
        assert!(a.usage.last_turn_usage.is_none());
    }

    #[test]
    fn only_last_accepted_response_sets_context() {
        let mut m = write();
        m["usage"] = json!({"prompt_tokens":50,"completion_tokens":10});
        let mut b = bad();
        b["usage"] = json!({"prompt_tokens":100,"completion_tokens":12});
        let a = run(vec![m, b, msg("done")]);
        assert_eq!(a.usage.session_total_tokens, 172);
        assert_eq!(a.usage.last_prompt_size_tokens, 50);
    }

    #[test]
    fn usage_never_reaches_history_or_next_request() {
        let mut m = write();
        m["usage"] = json!({"prompt_tokens":50,"irrelevant":"usage-marker"});
        let mut p = script(vec![m, msg("done")]);
        let mut a = Agent::default();
        a.turn("go", &mut p, 2).unwrap();
        assert!(a.history()[1].get("usage").is_none());
        assert!(!json!(p.seen).to_string().contains("usage-marker"));
    }

    #[test]
    fn length_retry_counts_both_responses() {
        let mut first = msg("part");
        first["finish_reason"] = json!("length");
        first["usage"] = json!({"prompt_tokens":20,"completion_tokens":4});
        let mut last = msg("done");
        last["usage"] = json!({"prompt_tokens":25,"completion_tokens":5});
        let mut a = Agent::default();
        a.turn("go", &mut script(vec![first, last]), 2).unwrap();
        assert_eq!(a.usage.session_total_tokens, 54);
        assert_eq!(a.usage.last_prompt_size_tokens, 25);
        assert_eq!(a.usage.session_api_calls, 2);
    }

    #[test]
    fn empty_retry_cost_matches_ledger() {
        let mut empty = msg("");
        empty["usage"] = json!({"prompt_tokens":30,"completion_tokens":0,"cost_usd":"0.25"});
        let a = run(vec![empty, msg("done")]);
        assert_eq!(a.usage.estimated_cost_usd, 0.25);
        assert_eq!(a.usage.session_api_calls, 2);
        assert_eq!(a.usage.priced_api_calls, 1);
        assert!(a.usage.last_turn_usage.is_none());
    }

    #[test]
    fn filter_is_counted_but_does_not_calibrate() {
        let mut filtered = msg("");
        filtered["finish_reason"] = json!("content_filter");
        filtered["usage"] = json!({"prompt_tokens":70});
        let mut a = Agent::default();
        assert!(a.turn("go", &mut script(vec![filtered]), 2).is_err());
        assert_eq!(a.usage.session_prompt_tokens, 70);
        assert!(a.usage.last_turn_usage.is_none());
    }

    #[test]
    fn interrupted_finish_preserves_meter_without_replay() {
        let mut interrupted = msg("partial");
        interrupted["finish_reason"] = json!("interrupted");
        interrupted["usage"] = json!({"completion_tokens":7});
        let mut a = Agent::default();
        assert!(a.turn("go", &mut script(vec![interrupted]), 1).is_err());
        assert_eq!(a.usage.session_completion_tokens, 7);
        assert!(a.history()[1].get("usage").is_none());
        assert!(a.usage.last_turn_usage.is_none());
    }
}
