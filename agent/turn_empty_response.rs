//! Empty response decisions and transient retry inputs for the conversation loop.
use serde_json::{json, Value};
/// Provider and pricing adapters supply the per-streak guard for this session.
pub trait EmptyGuard {
    type Usage: Copy;
    fn record_empty_attempt(
        &mut self,
        retries: usize,
        model: &str,
        provider: &str,
        finish: &str,
        usage: Option<Self::Usage>,
        generated: bool,
    );
    fn empty_retry_budget(&self, usage: Option<Self::Usage>) -> usize;
    fn deterministic_empty(&self) -> bool;
    fn streak_cost_usd(&self) -> Option<f64>;
}

pub const NOTIFICATION_NO_REPLY_EXIT: &str = "notification_no_reply";
pub const MACHINERY_NO_REPLY_ROW: &str = "[SILENT]";
const TOOL_HINT:&str="You just executed tool calls but returned an empty response. Please process the tool results above and continue with the task.";
const INCOMPLETE_HINT:&str="[System: Your previous response contained only internal reasoning and never produced a visible answer or tool call. Do not keep thinking. Produce your final answer as plain text now (or make the tool call you were planning).]";

pub fn notification_turn_without_tool_round(messages: &[Value]) -> bool {
    for row in messages.iter().rev() {
        match row["role"].as_str() {
            Some("tool") => return false,
            Some("user") => {
                return matches!(
                    row["display_kind"].as_str(),
                    Some(
                        "internal_notification" | "process_complete" | "async_delegation_complete"
                    )
                )
            }
            _ => {}
        }
    }
    false
}

pub fn add_empty_response_retry_hint(api_messages: &mut [Value], hint: &str) -> String {
    let Some(row) = api_messages.last_mut() else {
        return String::new();
    };
    if hint.is_empty() || !matches!(row["role"].as_str(), Some("user" | "tool")) {
        return String::new();
    }
    let suffix = format!("\n\n{hint}");
    if let Some(parts) = row["content"].as_array_mut() {
        parts.push(json!({"type":"text","text":suffix}));
    } else {
        let current = row["content"].as_str().unwrap_or("");
        row["content"] = json!(format!("{current}{suffix}"));
    }
    suffix
}

#[derive(Default)]
pub struct EmptyState<G> {
    pub guard: G,
    pub empty_retries: usize,
    pub thinking_retries: u8,
    pub post_tool_retried: bool,
    pub last_content_with_tools: Option<String>,
    pub housekeeping_only: bool,
    pub previewed: bool,
    pub reused_text: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum EmptyResponseVerdict {
    Complete {
        text: String,
        exit: &'static str,
    },
    Nudge(&'static str),
    Wait {
        seconds: f64,
        attempt: usize,
        budget: usize,
    },
    ConsiderFallback {
        deterministic: bool,
    },
    Exhausted {
        estimated_usd: Option<f64>,
    },
}

pub struct EmptyInput<'a, U> {
    pub model: &'a str,
    pub provider: &'a str,
    pub finish_reason: &'a str,
    pub usage: Option<U>,
    pub delivered_text: &'a str,
    pub reply_held: bool,
    pub fallback_available: bool,
    pub jitter: f64,
}

impl<G: EmptyGuard> EmptyState<G> {
    pub fn housekeeping_reply_line(&self, strip: impl Fn(&str) -> String) -> Option<String> {
        let text = self.last_content_with_tools.as_deref()?;
        if text.is_empty() || !self.housekeeping_only {
            return None;
        }
        let visible = strip(text).trim().to_owned();
        (!visible.is_empty()).then_some(visible)
    }
    pub fn take_housekeeping_reply_line(
        &mut self,
        held: bool,
        strip: impl Fn(&str) -> String,
    ) -> Option<String> {
        let line = self.housekeeping_reply_line(strip)?;
        self.last_content_with_tools = None;
        self.housekeeping_only = false;
        if !held {
            self.previewed = true;
            self.reused_text = Some(line.clone());
        }
        Some(line)
    }
    pub fn fallback_activated(&mut self, api_calls: &mut usize, compression_blocked: &mut bool) {
        self.empty_retries = 0;
        *api_calls = api_calls.saturating_sub(1);
        *compression_blocked = false;
    }
    pub fn terminal_empty(
        &self,
        messages: &mut Vec<Value>,
        mut row: Value,
    ) -> EmptyResponseVerdict {
        while messages.last().is_some_and(|m| {
            [
                "_thinking_prefill",
                "_empty_recovery_synthetic",
                "_empty_terminal_sentinel",
            ]
            .iter()
            .any(|k| m[*k] == true)
        }) {
            messages.pop();
        }
        if !row.is_object() {
            row = json!({});
        }
        row["role"] = json!("assistant");
        row["content"] = json!("(empty)");
        row["_empty_terminal_sentinel"] = json!(true);
        messages.push(row);
        EmptyResponseVerdict::Exhausted {
            estimated_usd: self.guard.streak_cost_usd(),
        }
    }

    pub fn recover_empty_response(
        &mut self,
        messages: &mut Vec<Value>,
        mut row: Value,
        input: EmptyInput<'_, G::Usage>,
        strip: impl Fn(&str) -> String,
    ) -> EmptyResponseVerdict {
        use EmptyResponseVerdict::*;
        let partial = strip(input.delivered_text);
        if !partial.trim().is_empty() {
            self.previewed = false;
            return Complete {
                text: partial.trim().into(),
                exit: "partial_stream_recovery",
            };
        }
        if !row.is_object() {
            row = json!({});
        }
        if input.finish_reason != "tool_calls" && notification_turn_without_tool_round(messages) {
            row["role"] = json!("assistant");
            row["content"] = json!(MACHINERY_NO_REPLY_ROW);
            row["display_kind"] = json!("hidden");
            messages.push(row);
            return Complete {
                text: String::new(),
                exit: NOTIFICATION_NO_REPLY_EXIT,
            };
        }
        if let Some(text) = self.take_housekeeping_reply_line(input.reply_held, &strip) {
            self.empty_retries = 0;
            return Complete {
                text,
                exit: "fallback_prior_turn_content",
            };
        }
        let raw = row["content"].as_str().unwrap_or_default();
        let lower = raw.to_ascii_lowercase();
        let inline = ["<think>", "<thinking>", "<reasoning>"]
            .iter()
            .any(|tag| lower.contains(*tag));
        if messages.iter().rev().take(5).any(|v| v["role"] == "tool")
            && !self.post_tool_retried
            && !inline
        {
            self.post_tool_retried = true;
            self.last_content_with_tools = None;
            self.housekeeping_only = false;
            return Nudge(TOOL_HINT);
        }
        let generated = inline
            || ["reasoning", "reasoning_content", "reasoning_details"]
                .iter()
                .any(|k| {
                    row[*k].as_str().is_some_and(|v| !v.is_empty())
                        || row[*k].as_array().is_some_and(|v| !v.is_empty())
                });
        if generated && self.thinking_retries < 2 {
            self.thinking_retries += 1;
            return Nudge(INCOMPLETE_HINT);
        }
        if strip(raw).trim().is_empty() {
            self.guard.record_empty_attempt(
                self.empty_retries,
                input.model,
                input.provider,
                input.finish_reason,
                input.usage,
                generated,
            );
            let budget = self.guard.empty_retry_budget(input.usage);
            let deterministic = self.guard.deterministic_empty();
            if !deterministic && self.empty_retries < budget {
                let seconds = super::retry_utils::jittered_backoff(
                    self.empty_retries.min(4) as u32 + 1,
                    5.,
                    60.,
                    0.5,
                    input.jitter,
                );
                self.empty_retries += 1;
                return Wait {
                    seconds,
                    attempt: self.empty_retries,
                    budget,
                };
            }
            if input.fallback_available {
                return ConsiderFallback { deterministic };
            }
        }
        self.terminal_empty(messages, row)
    }
}

use super::{
    empty_response_guard::{EmptyContext, EmptyResponseGuard},
    interrupt_control::InterruptControl,
    think_scrubber::strip_think_blocks,
    turn_tool_round::ToolReply,
};
use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

pub(crate) fn wait_for_retry(delay: Duration, control: &InterruptControl) {
    let start = Instant::now();
    while !control.is_interrupt_requested() {
        let left = delay.saturating_sub(start.elapsed());
        if left.is_zero() {
            break;
        }
        std::thread::sleep(left.min(Duration::from_millis(200)));
    }
}

pub(crate) fn jitter_sample() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let sample = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    sample as f64 / u64::MAX as f64
}

#[derive(Default)]
pub(crate) struct EmptyTurn {
    state: EmptyState<EmptyResponseGuard>,
    initialized: bool,
    hint: Option<&'static str>,
    dropped: Vec<Value>,
    retries_pending: bool,
}

pub(crate) enum RecoveryAction {
    Retry,
    Finish { row: Value, text: String },
    Stop(&'static str),
}

fn is_sentinel(row: &Value) -> bool {
    row["role"] == "assistant"
        && row["_empty_terminal_sentinel"] == true
        && row["content"] == "(empty)"
}

/// Keep the generated hint out of both SQLite and the next real user turn.
/// A preflight rebuild reads this same immutable overlay until intake.
impl EmptyTurn {
    pub(crate) fn prepare(&self, history: &mut Cow<'_, [Value]>) {
        if history.iter().any(is_sentinel) {
            history.to_mut().retain(|m| !is_sentinel(m));
        }
        if !self.dropped.is_empty() {
            history.to_mut().extend_from_slice(&self.dropped);
        }
        if let Some(hint) = self.hint {
            add_empty_response_retry_hint(history.to_mut(), hint);
        }
    }
    pub(crate) fn pending(&self) -> bool {
        self.retries_pending
    }
    pub(crate) fn received(&mut self) {
        self.hint = None;
        self.retries_pending = false;
    }
    pub(crate) fn reset_streak(&mut self) {
        self.state.empty_retries = 0;
        self.state.thinking_retries = 0;
        self.dropped.clear();
        self.received();
    }

    pub(crate) fn tool_result(&mut self, reply: ToolReply) {
        self.reset_streak();
        match reply {
            ToolReply::Answer(text) => {
                self.state.last_content_with_tools = Some(text);
                self.state.housekeeping_only = true;
            }
            ToolReply::Preserve => {}
            ToolReply::Clear => {
                self.state.last_content_with_tools = None;
                self.state.housekeeping_only = false;
            }
        }
    }

    pub(crate) fn missing_calls(&mut self, text: &str) -> bool {
        if self.dropped.len() >= 6 || super::intent_ack_wording::waits_on_user(text) {
            return false;
        }
        self.dropped
            .push(json!({"role":"assistant","content":text}));
        self.dropped.push(json!({"role":"user","content":super::turn_final_response::DROPPED_TOOLCALL_NUDGE_CONTENT}));
        self.retries_pending = true;
        true
    }

    pub(crate) fn recover(
        &mut self,
        agent: &crate::Agent,
        provider: &mut impl crate::Provider,
        row: Value,
        context: &EmptyContext,
        remaining: usize,
    ) -> RecoveryAction {
        if !self.initialized {
            self.state.guard = provider.empty_response_guard();
            self.initialized = true;
        }
        let finish = row["finish_reason"].as_str().unwrap_or("stop").to_owned();
        // Only the current turn's roles are needed. Prior tool arguments
        // and provider reasoning must never enter the terminal sentinel.
        let rows = agent.history();
        let start = rows.iter().rposition(|m| m["role"] == "user").unwrap_or(0);
        let mut recent: Vec<_> = rows[start..]
            .iter()
            .rev()
            .take(5)
            .map(|m| json!({"role":m["role"],"display_kind":m["display_kind"]}))
            .collect();
        recent.reverse();
        let decision = self.state.recover_empty_response(
            &mut recent,
            row,
            EmptyInput {
                provider: &context.provider,
                model: &context.model,
                usage: context.usage,
                finish_reason: &finish,
                delivered_text: "",
                reply_held: true,
                fallback_available: false,
                jitter: jitter_sample(),
            },
            strip_think_blocks,
        );
        use EmptyResponseVerdict::*;
        match decision {
            Complete { text, exit } => {
                let row = if exit == NOTIFICATION_NO_REPLY_EXIT {
                    json!({"role":"assistant","display_kind":"hidden","content":MACHINERY_NO_REPLY_ROW})
                } else {
                    json!({"role":"assistant","content":text,"finish_reason":"stop"})
                };
                return RecoveryAction::Finish { row, text };
            }
            Exhausted { estimated_usd } => {
                let mut warning =
                    "モデルから回答本文を取得できなかったため、再要求を終了しました。".to_owned();
                if let Some(cost) = estimated_usd {
                    warning.push_str(&format!(" 空応答の推定費用は {cost:.4} USD です。"));
                }
                provider.session_warning(warning);
                return RecoveryAction::Finish {
                    row: json!({"role":"assistant","content":"(empty)","_empty_terminal_sentinel":true}),
                    text: "(empty)".into(),
                };
            }
            ConsiderFallback { .. } => return RecoveryAction::Stop("empty response"),
            _ if remaining == 0 => return RecoveryAction::Stop("step budget exhausted"),
            Nudge(hint) => self.hint = Some(hint),
            Wait {
                seconds,
                attempt,
                budget,
            } => {
                provider.session_warning(format!(
                    "回答本文が空のため、{seconds:.1}秒後に再要求します（{attempt}/{budget}）。"
                ));
                provider.wait_for_empty_retry(Duration::from_secs_f64(seconds), &agent.interrupts);
            }
        }
        if agent.interrupts.is_interrupt_requested() {
            return RecoveryAction::Stop("turn interrupted");
        }
        self.retries_pending = true;
        RecoveryAction::Retry
    }
}

crate::native::patterns::compiled!(
    INLINE_THINK_PATTERN,
    r#"(?i)<think>|<thinking>|<reasoning>"#
);

crate::native::inputs::fields! {
    Msg {
        display_kind,
        role,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Tail {
        content,
    }
}

crate::native::inputs::assign! {
    AssistantMsg {
        set_content ["content"],
        set_display_kind ["display_kind"] => "hidden",
        set_empty_terminal_sentinel ["_empty_terminal_sentinel"] => true,
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_tool ["role"] eq => "tool",
        role_is_user ["role"] eq => "user",
    }
}

#[cfg(test)]
mod empty_decision_tests {
    use super::EmptyResponseVerdict::*;
    use super::*;
    use crate::agent::empty_response_guard::Usage;
    type State = EmptyState<EmptyResponseGuard>;
    fn input() -> EmptyInput<'static, Usage> {
        EmptyInput {
            model: "m",
            provider: "p",
            finish_reason: "stop",
            usage: None,
            delivered_text: "",
            reply_held: false,
            fallback_available: false,
            jitter: 0.,
        }
    }
    #[test]
    fn multimodal_hint_preserves_parts() {
        let mut rows =
            vec![json!({"role":"user","content":[{"type":"image_url","image_url":"a"}]})];
        let suffix = add_empty_response_retry_hint(&mut rows, "hint");
        assert_eq!(suffix, "\n\nhint");
        assert_eq!(rows[0]["content"][0]["image_url"], "a");
        assert_eq!(rows[0]["content"][1], json!({"type":"text","text":suffix}));
    }
    #[test]
    fn never_hint_on_assistant_or_system() {
        for role in ["assistant", "system", "developer"] {
            let mut rows = vec![json!({"role":role,"content":"old"})];
            assert_eq!(add_empty_response_retry_hint(&mut rows, "hint"), "");
            assert_eq!(rows[0]["content"], "old");
        }
        assert!(add_empty_response_retry_hint(&mut [], "hint").is_empty());
    }
    #[test]
    fn repeated_preflight_is_stable_and_canonical_input_untouched() {
        let mut e = EmptyTurn {
            hint: Some("note"),
            ..Default::default()
        };
        let source = vec![json!({"role":"user","content":"go"})];
        for _ in 0..2 {
            let mut h = Cow::Borrowed(source.as_slice());
            e.prepare(&mut h);
            assert_eq!(h[0]["content"], "go\n\nnote");
        }
        e.received();
        let mut h = Cow::Borrowed(source.as_slice());
        e.prepare(&mut h);
        assert!(matches!(h, Cow::Borrowed(_)));
        assert_eq!(h[0]["content"], "go");
    }
    #[test]
    fn only_flagged_assistant_sentinels_are_excluded() {
        let rows = vec![
            json!({"role":"user","content":"(empty)","_empty_terminal_sentinel":true}),
            json!({"role":"assistant","content":"(empty)"}),
            json!({"role":"assistant","content":"answer","_empty_terminal_sentinel":true}),
            json!({"role":"assistant","content":"(empty)","_empty_terminal_sentinel":true}),
        ];
        let mut h = Cow::Borrowed(rows.as_slice());
        EmptyTurn::default().prepare(&mut h);
        assert_eq!(&*h, &rows[..3]);
        assert_eq!(rows.len(), 4);
    }
    #[test]
    fn notification_is_quiet_until_tool_round() {
        for kind in [
            "process_complete",
            "async_delegation_complete",
            "internal_notification",
        ] {
            let mut rows = vec![json!({"role":"user","display_kind":kind})];
            assert!(notification_turn_without_tool_round(&rows));
            let v = State::default().recover_empty_response(
                &mut rows,
                Value::Null,
                input(),
                strip_think_blocks,
            );
            assert_eq!(
                v,
                Complete {
                    text: "".into(),
                    exit: NOTIFICATION_NO_REPLY_EXIT
                }
            );
            assert_eq!(rows[1]["display_kind"], "hidden");
            rows.push(json!({"role":"tool"}));
            assert!(!notification_turn_without_tool_round(&rows));
        }
    }
    #[test]
    fn lost_tool_finish_is_not_a_quiet_exit() {
        let mut rows = vec![json!({"role":"user","display_kind":"internal_notification"})];
        let mut i = input();
        i.finish_reason = "tool_calls";
        assert!(matches!(
            State::default().recover_empty_response(&mut rows, Value::Null, i, strip_think_blocks),
            Wait { .. }
        ));
    }
    #[test]
    fn visible_delivery_precedes_tool_hint() {
        let mut i = input();
        i.delivered_text = "<think>private</think>partial";
        let mut rows = vec![json!({"role":"tool"})];
        assert_eq!(
            State::default().recover_empty_response(&mut rows, Value::Null, i, strip_think_blocks),
            Complete {
                text: "partial".into(),
                exit: "partial_stream_recovery"
            }
        );
    }
    #[test]
    fn inline_reasoning_precedes_post_tool_hint() {
        let mut rows = vec![json!({"role":"tool"})];
        let mut state = State::default();
        let v = state.recover_empty_response(
            &mut rows,
            json!({"content":"<THINK>internal</THINK>"}),
            input(),
            strip_think_blocks,
        );
        assert_eq!(v, Nudge(INCOMPLETE_HINT));
        assert!(!state.post_tool_retried);
    }
    #[test]
    fn post_tool_hint_is_once() {
        let mut rows = vec![json!({"role":"tool"})];
        let mut state = State::default();
        assert_eq!(
            state.recover_empty_response(&mut rows, Value::Null, input(), strip_think_blocks),
            Nudge(TOOL_HINT)
        );
        assert!(matches!(
            state.recover_empty_response(&mut rows, Value::Null, input(), strip_think_blocks),
            Wait { .. }
        ));
    }
    #[test]
    fn structured_reasoning_gets_two_reminders() {
        for row in [
            json!({"reasoning":"a"}),
            json!({"reasoning_content":"a"}),
            json!({"reasoning_details":[{}]}),
        ] {
            let mut state = State::default();
            for _ in 0..2 {
                assert_eq!(
                    state.recover_empty_response(
                        &mut vec![],
                        row.clone(),
                        input(),
                        strip_think_blocks
                    ),
                    Nudge(INCOMPLETE_HINT)
                );
            }
            assert!(matches!(
                state.recover_empty_response(&mut vec![], row, input(), strip_think_blocks),
                Wait { attempt: 1, .. }
            ));
        }
    }
    #[test]
    fn jittered_wait_is_bounded() {
        let mut s = State {
            guard: EmptyResponseGuard::new(&json!({"enabled":false})),
            ..State::default()
        };
        for (idx, seconds) in [7.5, 15., 30.].into_iter().enumerate() {
            let mut i = input();
            i.jitter = 1.;
            assert_eq!(
                s.recover_empty_response(&mut vec![], json!({}), i, strip_think_blocks),
                Wait {
                    seconds,
                    attempt: idx + 1,
                    budget: 3
                }
            );
        }
    }
    #[test]
    fn stop_before_sleep() {
        let control = InterruptControl::default();
        control.request(None, true, None, None);
        wait_for_retry(Duration::from_secs(30), &control);
        assert!(control.is_interrupt_requested());
    }
    #[test]
    fn no_question_or_approval_as_missing_tool() {
        for text in ["Should I start?", "I'll check after you approve."] {
            let mut turn = EmptyTurn::default();
            assert!(!turn.missing_calls(text));
            assert!(!turn.pending());
        }
    }
    #[test]
    fn three_dropped_call_pairs_at_most() {
        let mut turn = EmptyTurn::default();
        for _ in 0..3 {
            assert!(turn.missing_calls("checking"));
        }
        assert!(!turn.missing_calls("checking"));
        let mut h = Cow::Owned(vec![]);
        turn.prepare(&mut h);
        assert_eq!(h.len(), 6);
        turn.tool_result(ToolReply::Clear);
        assert!(turn.dropped.is_empty());
    }
}
