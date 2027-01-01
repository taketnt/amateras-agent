//! Final text response decisions. The caller supplies projection and delegates storage and stop gates.
use serde_json::{json, Value};

const CODEX_ACK_CONTINUATION_NUDGE:&str="[System: Continue now. Execute the required tool calls and only send your final answer after completing the task.]";
const DEGENERATE_FINAL_NUDGE:&str="[System: Your previous message ended the turn with a fragment that is not a usable answer. If the task is unfinished, continue it and then give the complete answer. If that fragment WAS your complete answer, send it again exactly as before.]";
pub(crate) const DROPPED_TOOLCALL_NUDGE_CONTENT:&str="Your previous turn indicated a tool call but none was included. Do not narrate a plan or restate intent — issue the actual tool call now to continue the task.";
pub const HANDOFF_ECHO_RETRY_HINT:&str="[System: Your previous reply repeated the context-compaction handoff instead of answering. That summary is reference only. Reply to the latest user message now.]";
const FLAGS: [&str; 4] = [
    "_thinking_prefill",
    "_empty_recovery_synthetic",
    "_empty_terminal_sentinel",
    "_dropped_toolcall_nudge",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EchoAction {
    Keep,
    Retry,
    Empty,
}

pub fn handoff_echo_action(
    visible: &str,
    already_retried: bool,
    standalone_summary: bool,
) -> EchoAction {
    let head = visible.trim_start();
    let paraphrase = head
        .strip_prefix("[CONTEXT COMPACTION — REFERENCE ONLY]")
        .is_some_and(|tail| {
            let opening = tail.chars().take(400).collect::<String>().to_lowercase();
            (opening.contains("compacted") || opening.contains("handoff"))
                && tail.lines().any(|line| {
                    matches!(
                        line.trim_end(),
                        "## Historical Task Snapshot" | "## Active Task"
                    )
                })
        });
    let echoed = standalone_summary
        || head.starts_with("[PRIOR CONTEXT — for reference only; not a new message]")
        || (!head.contains("[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]")
            && (head.starts_with("[CONTEXT SUMMARY]:") || paraphrase));
    if !echoed {
        EchoAction::Keep
    } else if already_retried {
        EchoAction::Empty
    } else {
        EchoAction::Retry
    }
}

fn overlap(previous: &str, part: &str) -> usize {
    let target: Vec<_> = part.chars().collect();
    if target.len() < 32 {
        return 0;
    }
    let mut prefix = vec![0; target.len()];
    for i in 1..target.len() {
        let mut n = prefix[i - 1];
        while n > 0 && target[i] != target[n] {
            n = prefix[n - 1];
        }
        if target[i] == target[n] {
            n += 1;
        }
        prefix[i] = n;
    }
    let tail = previous
        .char_indices()
        .rev()
        .nth(target.len() - 1)
        .map_or(0, |(pos, _)| pos);
    let mut n = 0;
    for ch in previous[tail..].chars() {
        while n > 0 && ch != target[n] {
            n = prefix[n - 1];
        }
        if ch == target[n] {
            n += 1;
        }
    }
    if n >= 32 {
        n
    } else {
        0
    }
}

pub fn absorb_continuation_fragments(
    text: &str,
    parts: &[(String, bool)],
    messages: &mut [Value],
) -> (String, bool) {
    if parts.is_empty() {
        return (text.to_owned(), false);
    }
    for message in messages {
        if let Some(m) = message.as_object_mut() {
            m.remove("_length_continuation_fragment");
            m.remove("_length_continuation_nudge");
        }
    }
    let mut joined = String::new();
    let mut partial = false;
    for (part, stub) in parts
        .iter()
        .map(|(v, b)| (v.as_str(), *b))
        .chain(std::iter::once((text, false)))
    {
        let cut = if partial { overlap(&joined, part) } else { 0 };
        if cut == 0
            && !joined.is_empty()
            && !joined.ends_with(char::is_whitespace)
            && !part.is_empty()
            && !part.starts_with(char::is_whitespace)
        {
            joined.push('\n');
        }
        joined.extend(part.chars().skip(cut));
        partial = stub;
    }
    (joined, true)
}

#[derive(Default, Debug)]
pub struct TurnState {
    pub handoff_echo_retried: bool,
    pub codex_ack_continuations: u8,
    pub dropped_toolcall_retries: u8,
    pub truncated_response_parts: Vec<(String, bool)>,
    pub length_continue_retries: u32,
    pub empty_content_retries: u32,
    pub thinking_prefill_retries: u32,
    pub api_call_count: u32,
    pub prior_reply: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AckMode {
    Off,
    CodexOnly,
    #[default]
    Enabled,
}

#[derive(Default)]
pub struct Evidence {
    pub standalone_summary: bool,
    pub interrupted: bool,
    pub silence_needs_reply: bool,
    pub silence_marker: bool,
    pub prior_is_marker: bool,
    pub has_tools: bool,
    pub disable_stall_guards: bool,
    pub trailing_intent: bool,
    pub degenerate_after_tools: bool,
    pub intermediate_ack: bool,
    pub workspace: bool,
    pub ack_mode: AckMode,
    /// Only a host-approved, public answer from a provider explicitly supporting this behavior.
    pub approved_answer: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Continue,
    RecoverEmpty,
    Break,
    Return,
}

#[derive(Debug)]
pub struct FinalResponseVerdict {
    pub action: Action,
    pub final_response: Option<String>,
    pub exit_reason: String,
    pub retry_hint: Option<&'static str>,
    pub deliver_handoff: bool,
    pub result: Option<Value>,
}

impl FinalResponseVerdict {
    fn new(action: Action, why: &str) -> Self {
        Self {
            action,
            final_response: None,
            exit_reason: why.into(),
            retry_hint: None,
            deliver_handoff: true,
            result: None,
        }
    }
}

pub trait Finalization {
    fn visible_text(&self, raw: &str) -> String;
    fn settle_handoff(&mut self, deliver: bool);
    fn runaway_repetition(&self, text: &str) -> bool;
    fn continue_after_stop_gates(
        &mut self,
        row: &mut Value,
        text: &str,
        messages: &mut Vec<Value>,
    ) -> bool;
    fn transform(&mut self, text: &str) -> Option<String>;
    fn publish_held_final_row(&mut self, row: &mut Value, text: &str, joined: bool);
}

fn can_use_approved_answer(row: &Value, finish: &str, no_calls: bool) -> bool {
    finish == "stop"
        && no_calls
        && (row["content"].is_null()
            || row["content"].as_str().is_some_and(|v| v.trim().is_empty()))
        && row["reasoning_promotion_veto"] != true
        && !row["reasoning_details"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|v| {
                let kind = v["type"].as_str().unwrap_or("");
                kind.ends_with(".native_assistant")
                    || matches!(kind, "thinking" | "reasoning" | "redacted_thinking")
                        && (!v["signature"].is_null() || !v["data"].is_null())
            })
}

/// All three detectors spend the same two follow-ups. No synthetic
/// message grants permission or resets the enclosing iteration budget.
pub(crate) fn continuation_hint(
    state: &mut TurnState,
    evidence: &Evidence,
) -> Option<&'static str> {
    if state.codex_ack_continuations >= 2 || evidence.interrupted {
        return None;
    }
    let enabled = evidence.ack_mode != AckMode::Off;
    let stall = !evidence.disable_stall_guards && evidence.has_tools && evidence.trailing_intent;
    let fragment = !evidence.disable_stall_guards && enabled && evidence.degenerate_after_tools;
    let ack = enabled
        && evidence.has_tools
        && evidence.intermediate_ack
        && (evidence.ack_mode != AckMode::CodexOnly || evidence.workspace);
    let hint = if stall {
        CODEX_ACK_CONTINUATION_NUDGE
    } else if fragment {
        DEGENERATE_FINAL_NUDGE
    } else if ack {
        CODEX_ACK_CONTINUATION_NUDGE
    } else {
        return None;
    };
    state.codex_ack_continuations += 1;
    Some(hint)
}

pub(crate) fn append_continuation(messages: &mut Vec<Value>, mut row: Value, hint: &str) {
    row["finish_reason"] = json!("incomplete");
    messages.push(row);
    messages.push(json!({"role":"user","content":hint}));
}

pub fn finish_text_response(
    state: &mut TurnState,
    messages: &mut Vec<Value>,
    mut row: Value,
    finish: &str,
    evidence: &Evidence,
    host: &mut impl Finalization,
) -> FinalResponseVerdict {
    if !row.is_object() {
        return FinalResponseVerdict::new(Action::RecoverEmpty, "invalid_response");
    }
    let no_calls = row["tool_calls"].as_array().is_none_or(Vec::is_empty);
    let promoted = evidence
        .approved_answer
        .as_deref()
        .filter(|t| !t.is_empty() && can_use_approved_answer(&row, finish, no_calls));
    let raw = promoted
        .or_else(|| row["content"].as_str())
        .unwrap_or("")
        .to_owned();
    let visible = host.visible_text(&raw);
    let echo = handoff_echo_action(
        &visible,
        state.handoff_echo_retried,
        evidence.standalone_summary,
    );
    host.settle_handoff(echo == EchoAction::Keep);
    if echo != EchoAction::Keep {
        let mut verdict = if echo == EchoAction::Retry {
            state.handoff_echo_retried = true;
            let mut v = FinalResponseVerdict::new(Action::Continue, "handoff_echo");
            v.retry_hint = Some(HANDOFF_ECHO_RETRY_HINT);
            v
        } else {
            FinalResponseVerdict::new(Action::RecoverEmpty, "repeated_handoff")
        };
        verdict.deliver_handoff = false;
        return verdict;
    }
    if visible.trim().is_empty() {
        return FinalResponseVerdict::new(Action::RecoverEmpty, "empty_response");
    }
    state.empty_content_retries = 0;
    state.thinking_prefill_retries = 0;
    if evidence.silence_needs_reply
        && evidence.silence_marker
        && !evidence.prior_is_marker
        && !evidence.interrupted
        && promoted.is_none()
        && state.truncated_response_parts.is_empty()
        && state
            .prior_reply
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty())
    {
        let mut v = FinalResponseVerdict::new(Action::Break, "fallback_prior_turn_content");
        v.final_response = state.prior_reply.take();
        return v;
    }
    row["role"] = json!("assistant");
    row["finish_reason"] = json!(finish);
    if promoted.is_some() {
        row["api_content"] = json!(raw);
    }
    if let Some(hint) = continuation_hint(state, evidence) {
        append_continuation(messages, row, hint);
        return FinalResponseVerdict::new(Action::Continue, "incomplete");
    }
    state.codex_ack_continuations = 0;
    let (joined_text, joined) =
        absorb_continuation_fragments(&raw, &state.truncated_response_parts, messages);
    if joined {
        state.truncated_response_parts.clear();
        state.length_continue_retries = 0;
    }
    let mut answer = host.visible_text(&joined_text).trim().to_owned();
    if answer.chars().count() >= 16000 && host.runaway_repetition(&answer) {
        let mut v = FinalResponseVerdict::new(Action::Return, "truncated");
        v.result = Some(
            json!({"failed":true,"failure_reason":"truncated","failure_retryable":true,
            "error":"Repetitive output discarded before delivery","api_calls":state.api_call_count,"messages":messages}),
        );
        return v;
    }
    if promoted.is_some() {
        row["api_content"] = json!(answer);
    }
    if finish == "tool_calls" && no_calls && state.dropped_toolcall_retries < 3 {
        state.dropped_toolcall_retries += 1;
        row["_dropped_toolcall_nudge"] = json!(true);
        messages.push(row);
        messages.push(json!({"role":"user","content":DROPPED_TOOLCALL_NUDGE_CONTENT,"_dropped_toolcall_nudge":true}));
        return FinalResponseVerdict::new(Action::Continue, "dropped_toolcall");
    }
    state.dropped_toolcall_retries = 0;
    while messages
        .last()
        .is_some_and(|m| FLAGS.iter().any(|k| m[*k] == true))
    {
        messages.pop();
    }
    if host.continue_after_stop_gates(&mut row, &answer, messages) {
        return FinalResponseVerdict::new(Action::Continue, "stop_gate");
    }
    if !evidence.interrupted {
        if let Some(transformed) = host.transform(&answer) {
            answer = transformed;
            let field = if promoted.is_some() {
                "api_content"
            } else {
                "content"
            };
            row[field] = json!(answer);
        }
    }
    host.publish_held_final_row(&mut row, &answer, joined);
    messages.push(row);
    let mut v = FinalResponseVerdict::new(
        Action::Break,
        &format!("text_response(finish_reason={finish})"),
    );
    v.final_response = Some(answer);
    v
}

crate::native::inputs::edits! {
    Frag {
        pop_length_continuation_fragment remove ["_length_continuation_fragment"] => null,
        pop_length_continuation_nudge remove ["_length_continuation_nudge"] => null,
    }
}

crate::native::inputs::assign! {
    FinalMsg {
        set_api_content ["api_content"],
        set_content ["content"],
        set_dropped_toolcall_nudge ["_dropped_toolcall_nudge"] => true,
    }
    InterimMsg {
        set_api_content ["api_content"],
    }
}
