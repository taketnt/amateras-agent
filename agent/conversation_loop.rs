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
    run_content(
        agent,
        &Value::from(prompt),
        provider,
        budget,
        store,
        compression,
    )
}

/// Keep validated content parts intact through retries and tool rounds.
pub(crate) fn run_content(
    agent: &mut Agent,
    prompt: &Value,
    provider: &mut impl Provider,
    budget: usize,
    store: Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
    compression: Option<&mut super::conversation_compression::Compression<'_>>,
) -> Result<String, String> {
    agent.retry_receipts = Default::default();
    agent.last_retry_receipts.clear();
    agent.provider_failures.clear();
    agent.turn_summary.begin();
    agent.tool_tally.reset();
    if let Some(tools) = &mut agent.registered {
        tools.begin_turn()
    }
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
    prompt: &Value,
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
    agent.check_paused()?;
    let mut validation = super::turn_tool_validation::Validation::default();
    agent.guardrails.reset_for_turn();
    if agent.interrupts.is_interrupt_requested() {
        return Err("turn interrupted".into());
    }
    let prior = if adopted && agent.history.last().is_some_and(|v| v["role"] == "user") {
        &agent.history[..agent.history.len() - 1]
    } else {
        &agent.history
    };
    agent.interrupts.begin_turn_steering();
    provider.begin_user_turn(prior);
    if !adopted {
        let mut input = json!({"role":"user","content":prompt});
        agent.plugin_notices.attach(&mut input);
        agent.history.push(input);
    }
    save(&mut store, agent, "input")?;
    let iterations = super::iteration_budget::IterationBudget::new(budget);
    let mut state = super::turn_final_response::TurnState::default();
    let mut had_tools = false;
    let mut empty = super::turn_empty_response::EmptyTurn::default();
    let mut recovery = super::turn_truncation::LengthRecovery::default();
    let mut sequence = super::turn_api_error::Sequence::default();
    fn stop_partial(
        store: &mut Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
        agent: &mut Agent,
        recovery: &super::turn_truncation::LengthRecovery,
    ) -> Result<(), String> {
        if let Some(mut part) = recovery.partial() {
            agent.reply_policy.scrub_message(&mut part);
            agent.history.push(part);
        }
        save(store, agent, "stopped")
    }
    while iterations.consume() {
        if agent.interrupts.is_interrupt_requested() {
            stop_partial(&mut store, agent, &recovery)?;
            return Err("turn interrupted".into());
        }
        if let Err(e) = agent.check_paused() {
            stop_partial(&mut store, agent, &recovery)?;
            return Err(e);
        }
        if iterations.used() > 1 {
            save(&mut store, agent, "following")?;
        }
        if let Some(tools) = &mut agent.registered {
            if let Err(e) = tools.refresh_directory() {
                stop_partial(&mut store, agent, &recovery)?;
                return Err(e.into());
            }
        }
        if sequence.probe_route_changed(provider) {
            stop_partial(&mut store, agent, &recovery)?;
            return Err("provider route changed before stream retry".into());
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
                (&empty, &mut sequence.repairs.patch),
            )
            .map(|(msg, calls)| {
                // Overflow retries are model calls too.
                for _ in 1..calls {
                    iterations.consume();
                }
                msg
            }),
            None => recovery.request(agent, provider, &empty, &mut sequence.repairs.patch),
        };
        agent.interrupts.set_active(false, false);
        if let Ok(response) = &reply {
            agent.usage.book(
                response.usage(),
                started.elapsed().as_secs_f64(),
                store.as_deref_mut(),
            )?;
        }
        if agent.interrupts.is_interrupt_requested() {
            stop_partial(&mut store, agent, &recovery)?;
            return Err("turn interrupted".into());
        }
        use super::turn_api_error::{Attempt, Next};
        let reply = match reply {
            Ok(Attempt::Reply(reply)) => *reply,
            Ok(Attempt::Failed(failure)) => {
                let Some(failure) =
                    sequence.prepare_probe(agent, provider, failure, iterations.remaining())
                else {
                    continue;
                };
                let mut outage = store
                    .as_deref_mut()
                    .zip(provider.outage_route())
                    .map(|(db, route)| super::provider_outage_budget::Budget::new(db, route));
                let decision = sequence.handle(
                    agent,
                    provider,
                    &failure,
                    iterations.remaining(),
                    outage.as_mut(),
                );
                if agent.interrupts.is_interrupt_requested() {
                    stop_partial(&mut store, agent, &recovery)?;
                    return Err("turn interrupted".into());
                }
                let decision = match decision {
                    Ok(action @ (Next::Compress(_) | Next::Payload)) => {
                        let window = if let Next::Compress(n) = action {
                            Some(n)
                        } else {
                            None
                        };
                        super::conversation_compression::recover_provider_window(
                            compression.as_deref_mut(),
                            agent,
                            store.as_deref_mut(),
                            window,
                            failure.repair.payload,
                            &mut sequence.compactions,
                        )
                        .map(|changed| {
                            if changed {
                                action
                            } else {
                                if let Some(last) = agent.provider_failures.last_mut() {
                                    last["action"] = json!("stop");
                                }
                                Next::Stop
                            }
                        })
                    }
                    other => other,
                };
                match decision {
                    Ok(Next::Stop) | Err(_) => {
                        stop_partial(&mut store, agent, &recovery)?;
                        return Err(decision.err().unwrap_or_else(|| failure.diagnostic()));
                    }
                    Ok(Next::Compress(_) | Next::Payload) => {
                        agent.retry_receipts.note_attempt(
                            "provider_overflow",
                            None,
                            0.,
                            str::to_owned,
                        );
                    }
                    _ => {}
                }
                continue;
            }
            Err(error) => {
                if sequence.pending || recovery.pending() || empty.pending() || validation.pending()
                {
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
                if sequence.pending || recovery.pending() || empty.pending() || validation.pending()
                {
                    stop_partial(&mut store, agent, &recovery)?
                }
                return Err(error);
            }
        };
        if msg["finish_reason"] == "interrupted" || msg["display_metadata"]["interrupted"] == true {
            recovery.finish(&mut msg);
            agent.reply_policy.scrub_message(&mut msg);
            agent.history.push(msg);
            save(&mut store, agent, "stopped")?;
            return Err("turn interrupted".into());
        }
        if super::turn_response_check::reasoning_deadline_exceeded(&msg) {
            recovery.finish(&mut msg);
            if let Some(mut partial) = super::turn_response_intake::expired_partial(&msg)? {
                if partial["codex_reasoning_items"].is_array()
                    || partial["reasoning_details"].is_array()
                {
                    super::message_metadata::stamp_reasoning_tokens(
                        &mut partial,
                        reply.usage.usage.tokens.reasoning_tokens,
                    );
                }
                agent.reply_policy.scrub_message(&mut partial);
                agent.history.push(partial);
            }
            save(&mut store, agent, "stopped")?;
            provider.session_warning(super::turn_response_intake::DEADLINE_NOTICE.to_owned());
            return Err(super::turn_response_check::REASONING_DEADLINE_EXCEEDED.into());
        }
        if let Some((db, route)) = store.as_deref_mut().zip(provider.outage_route()) {
            if super::provider_outage_budget::Budget::new(db, route)
                .finish(false)
                .is_err()
            {
                provider.session_warning("復旧記録を更新できませんでした。".into());
            }
        }
        sequence.received(agent);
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
        if msg["codex_reasoning_items"].is_array()
            || msg["reasoning_details"].is_array()
            || msg["anthropic_content_blocks"].is_array()
        {
            super::message_metadata::stamp_reasoning_tokens(
                &mut msg,
                reply.usage.usage.tokens.reasoning_tokens,
            );
        }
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
            let text = agent.reply_policy.redact_assistant_reply(&text);
            agent.usage.accept(&reply.usage);
            empty.reset_streak();
            msg["content"] = text.clone().into();
            if matches!(
                msg["finish_reason"].as_str(),
                None | Some("stop" | "end_turn")
            ) && state.codex_ack_continuations < 2
            {
                let mut evidence = provider.continuation_policy().evidence(
                    prompt,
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
        let slots = match validation.prepare_selected(
            &mut msg,
            &agent.history,
            &mut agent.retry_receipts,
            agent.registered.as_ref(),
        ) {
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
        if let Err(e) = agent.check_paused() {
            save(&mut store, agent, "stopped")?;
            return Err(e);
        }
        agent.interrupts.set_active(false, true);
        let round = super::turn_tool_round::run_tool_round(agent, msg, slots, store.as_deref_mut());
        agent.interrupts.set_active(false, false);
        empty.tool_result(round?);
        had_tools = true;
    }
    Err("step budget exhausted".into())
}

pub const ORDERED_CTX_FIELDS: &[&str] = &[
    "user_message",
    "original_user_message",
    "conversation_history",
    "effective_task_id",
    "turn_id",
    "_should_review_memory",
    "_plugin_user_context",
    "_ext_prefetch_cache",
    "messages",
    "active_system_prompt",
    "current_turn_user_idx",
    "_preflight_compression_blocked",
    "_spoken_reply_note",
];

crate::native::inputs::fields! {
    ApiKwargs {
        instructions,
        system,
    }
    Msg {
        content => "",
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text,
        type_field ["type"],
    }
    Result {
        completed,
        compression_deferred,
        compression_exhausted,
        current_turn_user_idx,
        error || "",
        failure_reason,
        messages,
    }
}

pub const MIN_CONTINUATION_OVERLAP: usize = 32;
pub const CANON_ARGS_CACHE_MAX: usize = 4096;
pub const CANON_ARGS_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
pub const FAILED_TURN_ERROR_MAX_CHARS: usize = 2000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    CodexResult {
        api_calls || 0,
    }
    Context {
        display_message,
        usage_window,
    }
    Last {
        content,
        role,
    }
    Meta {
        api_call_count => 0,
        failed => false,
        interrupted => false,
        task_id,
        turn_exit_reason,
        turn_id,
    }
    SessionRow {
        system_prompt,
        tool_names,
    }
    SystemMessage {
        content,
    }
}

crate::native::inputs::required! {
    Fn {
        arguments,
    }
    Prepared {
        messages,
    }
    Result {
        messages,
    }
    Tc {
        function,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    BaseUrl {
        localhost ["localhost"],
    }
    Tc {
        function ["function"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        compression_exhausted_or_compression_deferred ["compression_exhausted", "compression_deferred"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Am {
        tool_calls,
    }
    First {
        content,
        role,
    }
    Prepared {
        guidance,
    }
}

crate::native::inputs::assign! {
    Am {
        set_tool_calls ["tool_calls"],
    }
    Block {
        set_unverified ["unverified"] => true,
    }
    Boundary {
        set_display_metadata ["display_metadata"],
    }
    Extra {
        set_failure_resets_at ["failure_resets_at"],
        set_usage_limit ["usage_limit"],
        set_usage_window_message ["usage_window_message"],
    }
    Msg {
        set_content ["content"],
    }
    Result {
        set_refused_turn_boundary_row_id ["refused_turn_boundary_row_id"],
        set_user_intervened ["user_intervened"],
    }
}

crate::native::inputs::checks! {
    Context {
        has_usage_window ["usage_window"] truthy,
    }
    First {
        role_is_system ["role"] eq => "system",
    }
    Last {
        role_is_user ["role"] eq => "user",
    }
    Msg {
        role_is_tool ["role"] eq => "tool",
    }
    Result {
        completed_is_true ["completed"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Result {
        error_strip ["error"] trim true true => "",
    }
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

#[cfg(test)]
mod provider_attempt_tests {
    use super::*;
    use crate::agent::{
        compaction::{
            policy::CompactionPolicy,
            session::{CompactionSession, EngineAdapter, EngineResult},
        },
        conversation_compression::Compression,
        interrupt_control::InterruptControl,
        turn_api_error::{Attempt, ProviderPolicy},
        turn_recovery::RetryPatch,
        turn_truncation::RetryOptions,
    };
    use std::{collections::VecDeque, time::Duration};
    #[derive(Default)]
    struct Host {
        responses: VecDeque<Value>,
        options: Value,
        policy: ProviderPolicy,
        seen: Vec<Value>,
        delays: Vec<f64>,
        warnings: Vec<String>,
        cancel: bool,
        network: VecDeque<bool>,
        probes: usize,
        resize: Option<String>,
        targets: Vec<usize>,
        switched: std::cell::Cell<bool>,
        switch: bool,
    }
    impl Provider for Host {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            panic!("unexpected single shot")
        }
        fn attempt_for_turn(
            &mut self,
            h: &[Value],
            _: &InterruptControl,
            retry: RetryOptions,
            patch: &RetryPatch,
        ) -> Result<Attempt, String> {
            let mut request = self.options.clone();
            request["messages"] = json!(h);
            retry.apply(&mut request, &self.options);
            patch.apply(&mut request);
            self.seen.push(request.clone());
            let response = self.responses.pop_front().ok_or("transport failed")?;
            Attempt::from_response(response, &request, &self.options)
        }
        fn wait_for_provider_retry(&mut self, d: Duration, control: &InterruptControl) {
            self.delays.push(d.as_secs_f64());
            if self.cancel {
                control.request(None, true, None, None);
            }
        }
        fn wait_for_empty_retry(&mut self, _: Duration, _: &InterruptControl) {}
        fn outage_route(&self) -> Option<crate::agent::provider_outage_budget::Route> {
            if !self.switch {
                return None;
            }
            let model = if self.switched.replace(true) {
                "second"
            } else {
                "first"
            };
            Some(crate::agent::provider_outage_budget::Route::new(
                "demo", "", model,
            ))
        }
        fn provider_policy(&self) -> ProviderPolicy {
            self.policy
        }
        fn connection_reachable(&mut self) -> Option<bool> {
            self.probes += 1;
            self.network.pop_front()
        }
        fn session_warning(&mut self, s: String) {
            self.warnings.push(s)
        }
        fn shrink_inline_image(&mut self, src: &str, target: usize) -> Option<String> {
            assert!(src.starts_with("data:image/"));
            self.targets.push(target);
            self.resize.clone()
        }
    }
    fn host(responses: Vec<Value>) -> Host {
        Host {
            responses: responses.into(),
            options: json!({}),
            ..Default::default()
        }
    }
    fn fail(code: u16) -> Value {
        json!({"status_code":code,"error":{"message":"private","retry_after":1.25}})
    }
    fn done() -> Value {
        json!({"role":"assistant","content":"done","finish_reason":"stop"})
    }
    fn write() -> Value {
        json!({"role":"assistant","tool_calls":[{"type":"function","id":"a","function":{"name":"todo","arguments":{"todos":[{"id":"1","content":"one"}]}}}]})
    }
    fn cut() -> Value {
        json!({"role":"assistant","content":"part","finish_reason":"length"})
    }
    fn disconnected() -> Value {
        json!({"error":true,"type":"APIConnectionError","message":"connection refused"})
    }
    fn successful(p: &mut Host) -> Agent {
        let mut a = Agent::default();
        let n = p.responses.len();
        assert_eq!(a.turn("go", p, n).unwrap(), "done");
        assert_eq!(p.seen.len(), n);
        assert_eq!(a.usage.session_api_calls, n as u64);
        a
    }
    #[test]
    fn retried_call_keeps_messages_and_charges_usage() {
        let mut v = fail(429);
        v["usage"] = json!({"prompt_tokens":99,"completion_tokens":1});
        let mut reply = done();
        reply["usage"] = json!({"prompt_tokens":10,"completion_tokens":2});
        let mut p = host(vec![v, reply]);
        let a = successful(&mut p);
        assert_eq!(p.seen[0], p.seen[1]);
        assert_eq!(a.history().len(), 2);
        assert_eq!(a.usage.session_total_tokens, 112);
        assert_eq!(a.usage.last_prompt_size_tokens, 10);
        assert_eq!(p.delays, [1.25]);
        assert_eq!(a.retry_receipts()[0]["resolution"], "repaired");
        assert_eq!(a.provider_failures()[0]["action"], "retry");
        for v in [
            json!(p.warnings),
            json!(p.seen),
            json!(a.provider_failures()),
            json!(a.retry_receipts()),
            json!(a.history()),
        ] {
            assert!(!v.to_string().contains("private"))
        }
    }
    #[test]
    fn budget_is_checked_before_waiting() {
        for budget in 1..=4 {
            let mut p = host(vec![fail(503); 5]);
            let mut a = Agent::default();
            assert!(a.turn("go", &mut p, budget).is_err());
            assert_eq!(p.seen.len(), budget);
            assert_eq!(p.delays.len(), budget - 1);
            assert_eq!(a.provider_failures().last().unwrap()["action"], "stop");
            assert_eq!(a.history().len(), 1);
            if budget > 1 {
                assert_eq!(a.retry_receipts()[0]["resolution"], "exhausted");
                assert_eq!(a.retry_receipts()[0]["attempts"], budget - 1);
            }
        }
    }
    #[test]
    fn cancellation_fences_future_tool() {
        let mut p = host(vec![fail(503), write()]);
        p.cancel = true;
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 2).unwrap_err(), "turn interrupted");
        assert_eq!(p.seen.len(), 1);
        assert_eq!(a.todos.snapshot()["revision"], 0);
        assert_eq!(a.retry_receipts()[0]["resolution"], "stopped");
    }
    #[test]
    fn partial_tool_attempt_is_never_replayed() {
        let mut v = write();
        v["error"] = fail(503);
        let mut p = host(vec![v, write()]);
        let mut a = Agent::default();
        assert!(a.turn("go", &mut p, 2).is_err());
        assert_eq!(p.seen.len(), 1);
        assert!(p.delays.is_empty());
        assert_eq!(a.todos.snapshot()["revision"], 0);
        assert_eq!(a.provider_failures()[0]["partial"], true);
    }
    #[test]
    fn successful_tool_reopens_attempts_without_redispatch() {
        let mut p = host(vec![
            fail(503),
            fail(503),
            write(),
            fail(503),
            fail(503),
            done(),
        ]);
        let a = successful(&mut p);
        assert_eq!(a.todos.snapshot()["revision"], 1);
        assert_eq!(a.history().len(), 4);
        assert_eq!(p.seen[3], p.seen[5]);
        assert_eq!(a.retry_receipts().len(), 2);
        assert_eq!(a.provider_failures()[2]["attempt"], 1);
        assert_eq!(p.delays, [1.25; 4]);
    }
    #[test]
    fn partial_continuation_is_kept_only_once() {
        let mut p = host(vec![cut(), fail(503), done()]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 3).unwrap(), "part\ndone");
        assert_eq!(p.seen[1], p.seen[2]);
        assert_eq!(a.history().len(), 2);
        assert_eq!(a.history()[1]["content"], "part\ndone");
    }
    #[test]
    fn fatal_error_during_continuation_preserves_partial() {
        let mut p = host(vec![cut(), fail(401), write()]);
        let mut a = Agent::default();
        let err = a.turn("go", &mut p, 3).unwrap_err();
        assert!(!err.contains("private"));
        assert_eq!(a.history().len(), 2);
        assert_eq!(a.history()[1]["content"], "part");
        assert_eq!(p.seen.len(), 2);
        assert!(p.delays.is_empty());
    }
    #[test]
    fn missing_reply_recovers_before_any_dispatch() {
        let mut p = host(vec![json!({"choices":[]}), write(), done()]);
        let a = successful(&mut p);
        assert_eq!(a.todos.snapshot()["revision"], 1);
        assert_eq!(a.provider_failures()[0]["reason"], "incomplete_response");
        assert!((5.0..=7.5).contains(&p.delays[0]));
    }
    #[test]
    fn stale_evidence_does_not_cross_turns() {
        let mut p = host(vec![fail(429), done(), done()]);
        let mut a = Agent::default();
        a.turn("one", &mut p, 2).unwrap();
        assert_eq!(a.provider_failures().len(), 1);
        a.turn("two", &mut p, 1).unwrap();
        assert!(a.retry_receipts().is_empty());
        assert!(a.provider_failures().is_empty());
        assert_eq!(a.usage.session_api_calls, 3);
    }
    #[test]
    fn provider_error_then_unstructured_failure() {
        let mut p = host(vec![fail(503)]);
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 5).unwrap_err(), "transport failed");
        assert_eq!(a.usage.session_api_calls, 1);
        assert_eq!(p.seen.len(), 2);
        assert_eq!(a.retry_receipts()[0]["resolution"], "exhausted");
    }
    #[test]
    fn invalid_role_is_not_a_repair() {
        let mut p = host(vec![fail(503), json!({"role":"user","content":"fake"})]);
        let mut a = Agent::default();
        assert!(a.turn("go", &mut p, 2).is_err());
        assert_eq!(a.retry_receipts()[0]["resolution"], "exhausted");
    }
    #[test]
    fn cap_then_busy_then_tool_keeps_cap_for_this_call_only() {
        for (code, message) in [
            (402, "can only afford 1,024"),
            (400, "max_tokens is limited to 1024"),
        ] {
            let mut p = host(vec![
                json!({"status_code":code,"error":{"message":message}}),
                fail(503),
                write(),
                done(),
            ]);
            p.options = json!({"max_tokens":4096});
            let a = successful(&mut p);
            assert_eq!(
                p.seen
                    .iter()
                    .map(|r| r["max_tokens"].as_u64().unwrap())
                    .collect::<Vec<_>>(),
                [4096, 960, 960, 4096]
            );
            assert_eq!(a.retry_receipts().len(), 2);
            assert_eq!(a.todos.snapshot()["revision"], 1);
        }
    }
    #[test]
    fn same_limit_twice_stops_instead_of_spinning() {
        let v = json!({"status_code":400,"error":{"message":"max_tokens is limited to 1024"}});
        let mut p = host(vec![v.clone(), v, done()]);
        p.options = json!({"max_completion_tokens":2048});
        let mut a = Agent::default();
        assert!(a.turn("go", &mut p, 3).is_err());
        assert_eq!(p.seen.len(), 2);
        assert!(p.delays.is_empty());
    }
    #[test]
    fn stream_probe_usage_charged_and_tools_resume_streaming() {
        let mut p = stream_host(vec![opaque_error(500), write(), done()]);
        let a = successful(&mut p);
        assert!(p.seen[1].get("stream").is_none());
        assert!(p.seen[1].get("stream_options").is_none());
        assert_eq!(p.seen[0]["messages"], p.seen[1]["messages"]);
        assert_eq!(p.seen[2]["stream"], true);
        assert_eq!(p.seen[2]["stream_options"]["include_usage"], true);
        assert_eq!(a.provider_failures()[0]["action"], "stream_probe");
        assert_eq!(a.retry_receipts()[0]["resolution"], "repaired");
        assert_eq!(a.usage.session_total_tokens, 17);
        assert!(p.delays.is_empty());
    }
    fn opaque_error(status: u16) -> Value {
        json!({"status_code":status,"error":{"message":"private"},"usage":{"prompt_tokens":17}})
    }
    fn stream_host(events: Vec<Value>) -> Host {
        let mut p = host(events);
        p.policy.attempts = 1;
        p.policy.cycles = 0;
        p.options = json!({"stream":true,"stream_options":{"include_usage":true}});
        p
    }
    #[test]
    fn stream_probe_4xx_supersedes_opaque_failure() {
        let mut p = stream_host(vec![opaque_error(500), opaque_error(400)]);
        let mut agent = Agent::default();
        let error = agent.turn("question", &mut p, 2).unwrap_err();
        assert!(error.contains("400"), "{error}");
        assert_eq!(agent.usage.session_total_tokens, 34);
        assert!(!error.contains("private"));
    }
    #[test]
    fn stream_probe_repeat_5xx_keeps_original() {
        let mut p = stream_host(vec![opaque_error(502), opaque_error(503)]);
        let mut agent = Agent::default();
        assert!(agent
            .turn("question", &mut p, 2)
            .unwrap_err()
            .contains("502"));
        assert_eq!(agent.usage.session_total_tokens, 34);
    }
    #[test]
    fn stream_probe_window_survives_turns() {
        let mut p = stream_host(vec![opaque_error(500), done(), opaque_error(500), done()]);
        let mut agent = Agent::default();
        agent.turn("one", &mut p, 2).unwrap();
        assert!(agent.turn("two", &mut p, 2).is_err());
        assert_eq!(p.seen.len(), 3);
        assert_eq!(p.seen[2]["stream"], true);
    }
    #[test]
    fn probe_limits_route_switch_stops_before_dispatch() {
        let mut p = stream_host(vec![opaque_error(500), done()]);
        p.switch = true;
        let err = Agent::default().turn("go", &mut p, 2).unwrap_err();
        assert!(err.contains("route changed"), "{err}");
        assert_eq!(p.seen.len(), 1);
    }
    #[test]
    fn probe_limits_skip_after_output_or_wait_directive() {
        let mut partial = opaque_error(500);
        partial["_partial_stream"] = json!(true);
        for error in [partial, fail(503), opaque_error(400)] {
            let mut p = stream_host(vec![error, done()]);
            assert!(Agent::default().turn("go", &mut p, 2).is_err());
            assert_eq!(p.seen.len(), 1);
        }
    }
    #[test]
    fn probe_limits_exclude_incompatible_routes() {
        for opts in [
            json!({"provider":"llamacpp"}),
            json!({"api_mode":"anthropic_messages"}),
            json!({"api_mode":"codex_responses"}),
            json!({"stream":false}),
        ] {
            let mut p = stream_host(vec![opaque_error(500), done()]);
            p.options
                .as_object_mut()
                .unwrap()
                .extend(opts.as_object().unwrap().clone());
            assert!(Agent::default().turn("go", &mut p, 2).is_err());
            assert_eq!(p.seen.len(), 1);
        }
    }
    #[test]
    fn probe_limits_require_remaining_step() {
        let mut p = stream_host(vec![opaque_error(500), done()]);
        assert!(Agent::default().turn("go", &mut p, 1).is_err());
        assert_eq!(p.seen.len(), 1);
    }
    #[test]
    fn stream_compat_usage_rejected_once_in_turn() {
        let error = json!({"status_code":422,"detail":[{"type":"extra_forbidden","loc":["body","stream_options"]}]});
        let mut p = host(vec![error, write(), done(), done()]);
        p.policy.attempts = 1;
        p.options =
            json!({"stream":true,"stream_options":{"include_usage":true},"max_tokens":1234});
        let mut a = Agent::default();
        a.turn("one", &mut p, 3).unwrap();
        a.turn("two", &mut p, 1).unwrap();
        assert_eq!(p.seen[0]["messages"], p.seen[1]["messages"]);
        for i in [1, 2] {
            assert_eq!(p.seen[i]["stream"], true);
            assert!(p.seen[i].get("stream_options").is_none());
            assert_eq!(p.seen[i]["max_tokens"], 1234);
        }
        assert_eq!(p.seen[3]["stream_options"]["include_usage"], true);
        assert!(p.delays.is_empty());
    }
    #[test]
    fn stream_compat_separate_channel_repair() {
        let mut p = host(vec![
            json!({"status_code":400,"error":{"message":"Unknown stream_options"}}),
            json!({"status_code":400,"error":{"message":"Streaming not supported on this model"}}),
            done(),
        ]);
        p.options = json!({"stream":true,"stream_options":{"include_usage":true}});
        successful(&mut p);
        assert_eq!(p.seen[1]["stream"], true);
        assert_eq!(p.seen[2]["stream"], false);
        assert!(p.seen[2].get("stream_options").is_none());
        assert!(p.delays.is_empty());
    }
    #[test]
    fn stream_compat_no_replay_after_output_or_duplicate() {
        let error = json!({"status_code":400,"error":{"message":"unexpected stream_options"}});
        for partial in [false, true] {
            let mut first = error.clone();
            first["_partial_stream"] = partial.into();
            let mut p = host(vec![first, error.clone(), done()]);
            p.options = json!({"stream":true,"stream_options":{"include_usage":true}});
            assert!(Agent::default().turn("one", &mut p, 3).is_err());
            assert_eq!(p.seen.len(), if partial { 1 } else { 2 });
        }
    }
    #[test]
    fn reasoning_repair_is_local_to_turn() {
        let refusal = json!({"status_code":400,"error":{"message":"reasoning is mandatory. Supported levels: low"}});
        let mut p = host(vec![refusal.clone(), refusal, write(), done(), done()]);
        p.options = json!({"reasoning_effort":"high"});
        let mut a = Agent::default();
        a.turn("one", &mut p, 4).unwrap();
        a.turn("two", &mut p, 1).unwrap();
        assert_eq!(p.seen[1]["reasoning_effort"], "low");
        for i in [2, 3] {
            assert!(p.seen[i].get("reasoning_effort").is_none());
        }
        assert_eq!(p.seen[4]["reasoning_effort"], "high");
    }
    #[test]
    fn outage_then_reachable() {
        let mut p = host(vec![disconnected(), done()]);
        p.policy.attempts = 1;
        p.policy.offline_seconds = 60.;
        p.network = [false, false, true].into();
        let a = successful(&mut p);
        assert_eq!(p.probes, 3);
        assert_eq!(p.delays.len(), 2);
        assert!((4.0..=6.0).contains(&p.delays[0]));
        assert!((8.0..=12.0).contains(&p.delays[1]));
        assert_eq!(a.provider_failures()[0]["action"], "offline");
        assert_eq!(a.retry_receipts()[0]["cause"], "provider_offline");
    }
    #[test]
    fn offline_wait_is_capped() {
        let mut p = host(vec![disconnected(), done()]);
        p.policy.cycles = 0;
        p.policy.attempts = 1;
        p.policy.offline_seconds = 0.75;
        p.network = [false, false, true].into();
        let mut a = Agent::default();
        assert!(a.turn("go", &mut p, 2).is_err());
        assert_eq!(p.delays, [0.75]);
        assert_eq!(p.seen.len(), 1);
    }
    #[test]
    fn offline_limit_then_default_cycle() {
        let mut p = host(vec![disconnected(), done()]);
        p.policy.attempts = 1;
        p.policy.offline_seconds = 0.75;
        p.network = [false, false, true].into();
        let a = successful(&mut p);
        assert_eq!(p.delays[0], 0.75);
        assert!((15.0..=18.0).contains(&p.delays[1]));
        assert_eq!(a.provider_failures()[0]["action"], "auto_recovery");
    }
    #[test]
    fn no_external_probe_without_transport_evidence() {
        for (e, limit) in [(fail(503), 60.), (fail(429), 60.), (disconnected(), 0.)] {
            let mut p = host(vec![e, done()]);
            p.policy.offline_seconds = limit;
            successful(&mut p);
            assert_eq!(p.probes, 0);
        }
        for state in [None, Some(true)] {
            let mut p = host(vec![disconnected(), done()]);
            p.network = state.into_iter().collect();
            p.policy.offline_seconds = 60.;
            successful(&mut p);
            assert_eq!(p.probes, 1);
            assert_eq!(p.delays.len(), 1);
        }
    }
    #[test]
    fn cancel_during_offline_wait() {
        let mut p = host(vec![disconnected(), write()]);
        p.policy.offline_seconds = 60.;
        p.network = [false, true].into();
        p.cancel = true;
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 2).unwrap_err(), "turn interrupted");
        assert_eq!(p.probes, 1);
        assert_eq!(p.seen.len(), 1);
        assert_eq!(a.todos.snapshot()["revision"], 0);
    }
    #[test]
    fn provider_boundary_limits_apply_across_tool_rounds() {
        let mut p = host(vec![fail(503), write(), fail(503), done()]);
        p.policy.attempts = 1;
        p.policy.cycles = 1;
        let mut a = Agent::default();
        assert!(a.turn("go", &mut p, 4).is_err());
        assert_eq!(a.todos.snapshot()["revision"], 1);
        assert_eq!(p.delays, [1.25]);
        assert_eq!(a.provider_failures()[1]["action"], "stop");
    }
    #[test]
    fn provider_boundary_blocked_and_interrupted_rows() {
        for reply in [
            json!({"prompt_blocked":true,"choices":[]}),
            json!({"status_code":503,"choices":[{},{"finish_reason":"content_filter"}]}),
            json!({"status_code":503,"choices":[{"message":{"finish_reason":"content_filter"}}]}),
            json!({"status_code":503,"choices":[{"delta":{"reasoning_details":[{}]}}]}),
        ] {
            let mut p = host(vec![reply, write()]);
            let mut a = Agent::default();
            assert!(a.turn("go", &mut p, 2).is_err());
            assert!(p.delays.is_empty());
            assert_eq!(p.seen.len(), 1);
        }
    }
    #[test]
    fn provider_boundary_local_counts_not_sent() {
        let mut v = done();
        v["codex_reasoning_items"] =
            json!([{"type":"reasoning","encrypted_content":"z".repeat(135)}]);
        v["usage"] =
            json!({"completion_tokens":80,"completion_tokens_details":{"reasoning_tokens":50}});
        let mut p = host(vec![v]);
        let a = successful(&mut p);
        let last = a.history().last().unwrap();
        assert_eq!(last["display_metadata"]["reasoning_tokens"], 50);
        let plan = crate::agent::turn_request_assembly::assemble_api_request(
            a.history(),
            &[],
            &Value::Null,
        );
        assert!(plan.approx_tokens >= 50);
        assert!(!json!(plan.api_messages)
            .to_string()
            .contains("reasoning_tokens"));
    }
    #[test]
    fn opt_in_recovery_is_bounded() {
        let mut p = host(vec![fail(503), fail(503), done()]);
        p.policy.attempts = 1;
        p.policy.cycles = 2;
        let a = successful(&mut p);
        assert_eq!(p.delays, [1.25; 2]);
        assert_eq!(a.provider_failures()[1]["action"], "auto_recovery");
        assert!(p.warnings[1].contains("2/2"));
    }
    #[test]
    fn warning_never_echoes_provider() {
        let mut p = host(vec![
            json!({"status_code":429,"message":"private quota resets in 90 minutes","headers":{"Authorization":"private"}}),
            done(),
        ]);
        successful(&mut p);
        assert!(p.warnings[0].contains("90分"));
        assert!(!p.warnings[0].contains("private"));
        assert!(p.delays[0] <= 3.);
    }

    struct Compressor(usize);
    impl EngineAdapter for Compressor {
        fn count_tokens(&self, h: &[Value]) -> usize {
            h.len() * 100
        }
        fn compact(
            &mut self,
            mut h: Vec<Value>,
            _: usize,
            _: Option<&str>,
            _: bool,
            bypass: bool,
        ) -> Result<EngineResult, String> {
            assert!(bypass);
            h.drain(..2);
            if self.0 > 0 {
                h[0]["content"] = json!("x".repeat(self.0));
            }
            Ok(EngineResult {
                messages: h,
                fallback_used: false,
                aborted: false,
            })
        }
    }
    fn prior() -> Agent {
        let mut a = Agent::default();
        for _ in 0..4 {
            a.history
                .push(json!({"role":"user","content":"u".repeat(300)}));
            a.history.push(done());
        }
        a
    }
    fn compress(a: &mut Agent, p: &mut Host, size: usize) -> Result<String, String> {
        let mut session = CompactionSession::new(CompactionPolicy {
            enabled: true,
            threshold: 90000,
            max_attempts: 1,
            ..Default::default()
        });
        a.turn_with_compaction(
            "go",
            p,
            3,
            &mut Compression {
                session: &mut session,
                engine: &mut Compressor(size),
            },
        )
    }
    #[test]
    fn structured_overflow_uses_real_compaction_path() {
        for e in [
            fail(413),
            json!({"status_code":400,"error":{"message":"maximum context length is 8192 tokens"}}),
        ] {
            let mut p = host(vec![e, done()]);
            let mut a = prior();
            assert_eq!(compress(&mut a, &mut p, 0).unwrap(), "done");
            assert_eq!(p.seen[0]["messages"].as_array().unwrap().len(), 9);
            assert_eq!(p.seen[1]["messages"].as_array().unwrap().len(), 7);
            assert_eq!(a.history().len(), 8);
            assert_eq!(a.retry_receipts()[0]["cause"], "provider_overflow");
            assert_eq!(a.usage.session_api_calls, 2);
        }
    }
    #[test]
    fn payload_bytes_override_token_savings() {
        let mut p = host(vec![fail(413), done()]);
        let mut a = prior();
        let before = a.history.clone();
        assert!(compress(&mut a, &mut p, 1000).is_err());
        assert_eq!(a.history()[..8], before);
        assert_eq!(p.seen.len(), 1);
        assert_eq!(a.provider_failures()[0]["action"], "stop");
    }
    #[test]
    fn one_compaction_permitted_by_session() {
        let mut p = host(vec![fail(413), fail(413), done()]);
        let mut a = prior();
        assert!(compress(&mut a, &mut p, 0).is_err());
        assert_eq!(p.seen.len(), 2);
        assert_eq!(a.history().len(), 7);
    }
    #[test]
    fn no_runtime_no_overflow_retry() {
        let mut p = host(vec![fail(413), done()]);
        let mut a = prior();
        assert!(a.turn("go", &mut p, 2).is_err());
        assert_eq!(p.seen.len(), 1);
        assert_eq!(a.provider_failures()[0]["action"], "stop");
    }
    #[test]
    fn large_current_user_never_loses_text() {
        let mut a = prior();
        let prompt = "x".repeat(70000);
        let mut p = host(vec![
            json!({"status_code":413,"message":"payload too large, maximum 64 KiB"}),
            done(),
        ]);
        let mut session = CompactionSession::new(CompactionPolicy {
            enabled: true,
            ..Default::default()
        });
        let mut runtime = Compression {
            session: &mut session,
            engine: &mut Compressor(0),
        };
        assert!(a
            .turn_with_compaction(&prompt, &mut p, 2, &mut runtime)
            .is_err());
        assert_eq!(p.seen.len(), 1);
        assert_eq!(a.history().last().unwrap()["content"], prompt);
    }
    fn photo(url: &str) -> Agent {
        let mut a = Agent::default();
        a.history
            .push(json!({"role":"user","content":[{"type":"image_url","image_url":{"url":url}}]}));
        a.history.push(done());
        a
    }
    #[test]
    fn shrink_is_ephemeral_and_survives_tool_round() {
        let original = format!("data:image/jpeg;base64,{}", "A".repeat(300000));
        let mut a = photo(&original);
        let mut p = host(vec![fail(413), write(), done(), done()]);
        let reduced = "data:image/jpeg;base64,YQ==";
        p.resize = Some(reduced.into());
        a.turn("go", &mut p, 3).unwrap();
        a.turn("next", &mut p, 1).unwrap();
        assert_eq!(p.targets.len(), 1);
        for (i, expected) in [
            (0, original.as_str()),
            (1, reduced),
            (2, reduced),
            (3, original.as_str()),
        ] {
            assert_eq!(
                p.seen[i]["messages"][0]["content"][0]["image_url"]["url"],
                expected
            );
        }
        assert_eq!(a.history()[0]["content"][0]["image_url"]["url"], original);
        assert_eq!(a.todos.snapshot()["revision"], 1);
    }
    #[test]
    fn no_remote_or_nonimage_resize() {
        for prefix in [
            "https://example.invalid/",
            "data:text/plain;base64,",
            "data:image/svg+xml;base64,",
        ] {
            let mut a = photo(&format!("{prefix}{}", "A".repeat(300000)));
            let mut p = host(vec![fail(413), done()]);
            assert!(a.turn("go", &mut p, 2).is_err());
            assert!(p.targets.is_empty());
        }
    }
    #[test]
    fn no_second_request_without_smaller_local_image() {
        let url = format!("data:image/png;base64,{}", "A".repeat(300000));
        for replacement in [
            None,
            Some(url.clone()),
            Some("https://example.invalid/".into()),
            Some("data:image/png;base64,".into()),
        ] {
            let mut a = photo(&url);
            let mut p = host(vec![fail(413), done()]);
            p.resize = replacement;
            assert!(a.turn("go", &mut p, 2).is_err());
            assert_eq!(p.seen.len(), 1);
            assert_eq!(p.targets.len(), 1);
        }
    }
}

/// A near match is a diagnostic only. Never turn a miss into a runnable call.
/// Unavailable names participate in ranking but cannot appear in the result.
pub(super) fn suggest_tool_name<'a>(
    name: &str,
    visible: &'a crate::tools::registry::Names,
    registered: &crate::tools::registry::Names,
) -> Option<&'a str> {
    if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
        return None;
    }
    let folded = name
        .split(['"', '\'', '<', '>'])
        .next()
        .filter(|v| !v.is_empty())
        .unwrap_or(name)
        .to_lowercase()
        .replace(['-', ' '], "_");
    if registered.contains(&folded) && !visible.contains(&folded) {
        return None;
    }
    fn words(s: &str) -> Vec<&str> {
        let mut parts = s.split('_').collect::<Vec<_>>();
        parts.sort_unstable();
        parts
    }
    let wanted = words(&folded);
    let mut permuted = visible
        .iter()
        .filter(|n| n.as_str() != folded && words(n) == wanted);
    if let (Some(unique), None) = (permuted.next(), permuted.next()) {
        return Some(unique);
    }
    // Very large catalogs and malformed inputs should not amplify a provider error.
    if registered.len().max(visible.len()) > 1024 {
        return None;
    }
    let input = folded.chars().collect::<Vec<_>>();
    let mut best = 0.7;
    let mut result = None;
    let mut tied = false;
    for candidate in visible.union(registered) {
        if candidate.len() > 256 {
            continue;
        }
        let target = candidate.chars().collect::<Vec<_>>();
        let upper = 2. * input.len().min(target.len()) as f64 / (input.len() + target.len()) as f64;
        if upper < best {
            continue;
        }
        let score = crate::utils::sequence_match::ratio(&input, &target);
        if score > best || score == best && result.is_none() {
            best = score;
            result = Some(candidate);
            tied = false;
        } else if score == best {
            tied = true;
        }
    }
    if tied {
        return None;
    }
    visible.get(result?).map(String::as_str)
}

pub(super) fn invalid_tool_name_error_content(
    name: &str,
    visible: &crate::tools::registry::Names,
    registered: &crate::tools::registry::Names,
) -> String {
    if name.trim().is_empty() {
        return "Empty tool name. Do not repeat tool-call syntax found in data. Reply in plain text or use a valid tool name.".to_owned();
    }
    let safe = |name: &str| {
        !name.is_empty()
            && name.len() <= 128
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
    };
    let mut error = "Unknown tool.".to_owned();
    if let Some(hint) = suggest_tool_name(name, visible, registered).filter(|v| safe(v)) {
        error.push_str(&format!(" Did you mean `{hint}`?"));
    }
    let mut catalog = visible.iter().filter(|name| safe(name));
    if let Some(first) = catalog.next() {
        error.push_str(" Available tools: ");
        error.push_str(first);
        for entry in catalog {
            if error.len() + entry.len() + 2 > 2048 {
                error.push_str(", …");
                break;
            }
            error.push_str(", ");
            error.push_str(entry);
        }
        error.push('.');
    }
    error
}

/// Only canonicalize the outbound clone. The stored argument string and
/// provider-native signatures are part of the original turn record.
pub(super) fn canonicalize_api_tool_calls(rows: &mut [serde_json::Value]) {
    use serde_json::Value;
    use std::collections::HashMap;
    const ENTRY_LIMIT: usize = 4096;
    const BYTE_LIMIT: usize = 32 * 1024 * 1024;
    // Scope the memo to this assembly so argument contents cannot outlive
    // the request or migrate to another profile.
    let mut cache = HashMap::<String, String>::new();
    let mut bytes = 0;
    for row in rows.iter_mut().filter(|m| m["role"] == "assistant") {
        let Some(calls) = row.get_mut("tool_calls").and_then(Value::as_array_mut) else {
            continue;
        };
        for call in calls {
            let Some(arg) = call
                .get_mut("function")
                .and_then(|f| f.get_mut("arguments"))
            else {
                continue;
            };
            let raw = match arg {
                Value::String(raw) => raw,
                Value::Object(_) | Value::Array(_) | Value::Number(_) | Value::Bool(_) => {
                    *arg = Value::String(ascii_json(arg));
                    continue;
                }
                Value::Null => continue,
            };
            if let Some(saved) = cache.get(raw) {
                raw.clone_from(saved);
                continue;
            }
            // Invalid persisted calls have already been paired with a
            // corruption result by sanitize_tool_call_arguments.
            let Ok(value) = serde_json::from_str::<Value>(raw) else {
                continue;
            };
            let canonical = ascii_json(&value);
            let size = raw.len().saturating_add(canonical.len());
            if cache.len() < ENTRY_LIMIT && size <= BYTE_LIMIT - bytes {
                bytes += size;
                cache.insert(std::mem::replace(raw, canonical.clone()), canonical);
            } else {
                *raw = canonical;
            }
        }
    }
}
fn ascii_json(value: &serde_json::Value) -> String {
    use std::fmt::Write;
    let raw = crate::persistence::core::canonical::canonical_dumps(value);
    if raw.bytes().all(|b| b < 127) {
        return raw;
    }
    let mut encoded = String::with_capacity(raw.len());
    for c in raw.chars() {
        if (c as u32) < 127 {
            encoded.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0u16; 2]) {
                let _ = write!(&mut encoded, "\\u{unit:04x}");
            }
        }
    }
    encoded
}
