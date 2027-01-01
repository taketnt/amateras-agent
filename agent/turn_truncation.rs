//! Length continuation and interrupted stream bookkeeping. No I/O.
use serde_json::{json, Value};

pub fn partial_result(
    messages: &[Value],
    api_calls: u32,
    answer: &str,
    error: Option<&str>,
    failed: bool,
) -> Value {
    let mut result = json!({"final_response":answer,"messages":messages,"api_calls":api_calls,
        "completed":false,"error":error.unwrap_or(answer)});
    result[if failed { "failed" } else { "partial" }] = json!(true);
    result
}

pub fn boosted_output_cap(
    requested: Option<u64>,
    n: u32,
    base: Option<u64>,
    limit: Option<u64>,
) -> u64 {
    let requested = requested.filter(|v| *v > 0);
    let base = base.filter(|v| *v > 0).or(requested).unwrap_or(4096);
    let anchor = requested.unwrap_or(base);
    let ceiling = limit.filter(|v| *v > 0).unwrap_or(u64::MAX);
    if anchor >= ceiling {
        return anchor;
    }
    base.saturating_mul(1u64 << n.min(63))
        .max(requested.unwrap_or(0))
        .min(32768.max(anchor.saturating_mul(2)))
        .min(ceiling)
}

pub fn prompt_filled_window(prompt: u64, context: u64) -> bool {
    context > 0 && prompt > 0 && context.saturating_sub(prompt) < 512
}

pub fn collapse_continuation_trail(
    messages: &mut Vec<Value>,
    user_idx: Option<usize>,
    finish: &str,
    parts: Option<&[(String, bool)]>,
    join_visible: impl FnOnce(&[(String, bool)]) -> String,
) -> String {
    if parts.is_none() && user_idx.is_none_or(|i| i >= messages.len()) {
        return String::new();
    }
    let start = user_idx.map_or(0, |i| i.saturating_add(1).min(messages.len()));
    let mut collected = Vec::new();
    let mut found = false;
    let tail = messages.split_off(start);
    for m in tail {
        if m["_length_continuation_fragment"] == true || m["_length_continuation_nudge"] == true {
            found = true;
            if m["_length_continuation_fragment"] == true {
                if let Some(text) = m["content"].as_str().filter(|t| !t.is_empty()) {
                    collected.push((text.into(), false));
                }
            }
        } else {
            messages.push(m);
        }
    }
    if !found && parts.is_none() {
        return String::new();
    }
    let partial = join_visible(parts.unwrap_or(&collected)).trim().to_owned();
    if !partial.is_empty() {
        messages.push(json!({"role":"assistant","content":partial,"finish_reason":finish}));
    }
    partial
}

#[derive(Default)]
pub struct TruncationState {
    pub length_retries: u32,
    pub tool_retries: u32,
    pub parts: Vec<(String, bool)>,
    pub disable_reasoning: bool,
    pub incomplete_retries: u32,
    pub reasoning_only_streak: u32,
}

#[derive(Debug, PartialEq)]
pub enum TruncationVerdict {
    RetryTool(u64),
    ContinueText,
    CollapsePartial,
    ConsiderFallback,
    Stop(&'static str),
}

#[derive(Default)]
pub struct TruncationInput<'a> {
    pub mode: &'a str,
    pub finish: &'a str,
    pub stub: bool,
    pub overflow_terminal: bool,
    pub repeated: bool,
    pub exhausted_thinking: bool,
    pub window_filled: bool,
    pub requested: Option<u64>,
    pub output_limit: Option<u64>,
    pub base: Option<u64>,
    pub continuation_prompt: &'a str,
}

impl TruncationState {
    pub fn recover_from_truncation(
        &mut self,
        mut row: Value,
        messages: &mut Vec<Value>,
        e: &TruncationInput<'_>,
    ) -> TruncationVerdict {
        use TruncationVerdict::*;
        if e.overflow_terminal {
            return Stop("context_overflow");
        }
        if !row.is_object() {
            return Stop("truncated");
        }
        let tools = row["tool_calls"].as_array().is_some_and(|a| !a.is_empty());
        if !tools && (e.repeated || e.exhausted_thinking) {
            return Stop("truncated");
        }
        if !matches!(
            e.mode,
            "chat_completions" | "bedrock_converse" | "anthropic_messages" | "codex_responses"
        ) {
            return Stop("truncated");
        }
        if tools {
            if self.tool_retries >= 4 {
                return Stop(if e.stub { "timeout" } else { "truncated" });
            }
            self.tool_retries += 1;
            return RetryTool(boosted_output_cap(
                e.requested,
                self.tool_retries,
                e.base,
                e.output_limit,
            ));
        }
        self.length_retries = self.length_retries.saturating_add(1);
        if let Some(content) = row["content"].as_str().filter(|s| !s.is_empty()) {
            self.parts.push((content.into(), e.stub));
            row["role"] = json!("assistant");
            row["finish_reason"] = json!(e.finish);
            row["_length_continuation_fragment"] = json!(true);
            messages.push(row);
        } else if !e.stub {
            self.disable_reasoning = true;
        }
        if self.length_retries >= 4 || e.window_filled {
            self.disable_reasoning = false;
            return CollapsePartial;
        }
        messages.push(json!({"role":"user","content":e.continuation_prompt,"_length_continuation_nudge":true}));
        ContinueText
    }

    pub fn continue_codex_incomplete(
        &mut self,
        messages: &mut Vec<Value>,
        mut incoming: Value,
        reasoning_only: bool,
        same_visible: bool,
        nudge: &str,
    ) -> TruncationVerdict {
        self.incomplete_retries = self.incomplete_retries.saturating_add(1);
        self.reasoning_only_streak = if reasoning_only {
            self.reasoning_only_streak.saturating_add(1)
        } else {
            0
        };
        let replayable = incoming["content"].as_str().is_some_and(|s| !s.is_empty())
            || ["codex_message_items", "codex_reasoning_items"]
                .iter()
                .any(|k| incoming[*k].as_array().is_some_and(|a| !a.is_empty()));
        if incoming.is_object() && (replayable || reasoning_only) {
            incoming["role"] = json!("assistant");
            incoming["finish_reason"] = json!("incomplete");
            if let Some(prior) = messages.last_mut().filter(|m| {
                same_visible && m["role"] == "assistant" && m["finish_reason"] == "incomplete"
            }) {
                position_continuation_after_prior(prior, &mut incoming);
                for key in [
                    "content",
                    "reasoning",
                    "reasoning_content",
                    "reasoning_details",
                    "codex_reasoning_items",
                    "codex_message_items",
                ] {
                    let Some(value) = incoming.get(key) else {
                        continue;
                    };
                    if key == "codex_reasoning_items" {
                        if let (Some(old), Some(new)) =
                            (prior[key].as_array_mut(), value.as_array())
                        {
                            old.extend(new.iter().cloned());
                            continue;
                        }
                    }
                    prior[key] = value.clone();
                }
            } else {
                messages.push(incoming);
            }
        }
        if self.reasoning_only_streak >= 3 {
            return TruncationVerdict::ConsiderFallback;
        }
        if self.incomplete_retries >= 3 && !reasoning_only {
            return TruncationVerdict::Stop("incomplete_response");
        }
        if (!replayable || self.incomplete_retries >= 2)
            && messages.last().is_some_and(|m| m["role"] == "assistant")
        {
            messages.push(json!({"role":"user","content":nudge}));
        }
        TruncationVerdict::ContinueText
    }
}

pub fn position_continuation_after_prior(prior: &Value, incoming: &mut Value) {
    const FIELDS: [&str; 2] = ["codex_reasoning_items", "codex_message_items"];
    let last = FIELDS
        .iter()
        .flat_map(|key| prior[*key].as_array().into_iter().flatten())
        .filter_map(|item| item["_codex_output_index"].as_i64())
        .max()
        .unwrap_or(-1);
    if last < 0 || !incoming.is_object() {
        return;
    }
    for key in FIELDS {
        if let Some(rows) = incoming.get_mut(key).and_then(Value::as_array_mut) {
            for row in rows {
                if let Some(index) = row["_codex_output_index"].as_i64() {
                    row["_codex_output_index"] =
                        json!(index.saturating_add(last).saturating_add(1));
                }
            }
        }
    }
}

/// Overrides for one model request. Never mutate the provider's defaults.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RetryOptions {
    pub output_cap: Option<u64>,
    pub disable_reasoning: bool,
}

impl RetryOptions {
    pub(crate) fn apply(self, request: &mut Value, options: &Value) {
        if let Some(cap) = self.output_cap {
            let compat = super::request_compat::resolve_request_compat(options);
            let key = compat.max_tokens_param.as_deref().unwrap_or_else(|| {
                if options["max_completion_tokens"].is_u64() {
                    "max_completion_tokens"
                } else {
                    "max_tokens"
                }
            });
            if !compat.unsupported_params.contains(key) {
                request[key] = json!(cap);
            }
        }
        if self.disable_reasoning {
            if let Some(map) = request.as_object_mut() {
                map.remove("reasoning_effort");
                map.remove("thinking");
                map.remove("reasoning");
            }
        }
    }
}

const OUTPUT_NUDGE:&str="[System: Your previous response was truncated by the output length limit. Continue exactly where you left off. Do not restart or repeat prior text. Finish the answer directly.]";
const NETWORK_NUDGE:&str="[System: The previous response was cut off by a network error mid-stream — a transport interruption, NOT a change in your capabilities. Your tools are still fully available; call them as normal and ignore any earlier claim that you lack tool access. Continue the task from where you left off. Do not restart or repeat prior text.]";

fn continuation_prompt(info: &super::turn_response_check::LengthInfo) -> String {
    if !info.dropped_tools.is_empty() {
        let names = info
            .dropped_tools
            .iter()
            .take(3)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        return format!("[System: Your previous tool call ({names}) was cut off before delivery. Do not repeat the same large call. Split the content into smaller calls with arguments under 8K tokens each. No incomplete call was executed.]");
    }
    if info.stub {
        NETWORK_NUDGE.into()
    } else {
        OUTPUT_NUDGE.into()
    }
}

/// The durable transcript is append-only. Fragments and synthetic prompts
/// live in an overlay until the next complete message or terminal failure.
#[derive(Default)]
pub(crate) struct LengthRecovery {
    state: TruncationState,
    overlay: Vec<Value>,
    next: RetryOptions,
    scrubber: super::think_scrubber::StreamingThinkScrubber,
}

impl LengthRecovery {
    pub(crate) fn pending(&self) -> bool {
        self.next != RetryOptions::default() || !self.overlay.is_empty()
    }
    pub(crate) fn request(
        &self,
        agent: &mut crate::Agent,
        provider: &mut impl crate::Provider,
        empty: &super::turn_empty_response::EmptyTurn,
        patch: &mut super::turn_recovery::RetryPatch,
    ) -> Result<super::turn_api_error::Attempt, String> {
        patch.tools = agent.registered.as_ref().map(|r| r.definitions_arc());
        let mut history = agent.model_history()?;
        patch.payload.apply(&mut history);
        empty.prepare(&mut history);
        if !self.overlay.is_empty() {
            history.to_mut().extend_from_slice(&self.overlay);
        }
        let steer = super::agent_runtime_helpers::pending_steer_for_request(agent, &history);
        if let Some(row) = &steer {
            history.to_mut().push(row.clone());
        }
        let result = provider.attempt_for_turn(&history, &agent.interrupts, self.next, patch);
        if let Some(row) = steer {
            agent.history.push(row);
        }
        if matches!(&result, Ok(super::turn_api_error::Attempt::Reply(_))) {
            agent.interrupts.note_model_response();
        }
        result
    }

    /// Never keep a provider's unfinished tool arguments or reasoning fields.
    pub(crate) fn retry(
        &mut self,
        msg: Value,
        info: &super::turn_response_check::LengthInfo,
        tools: bool,
    ) -> Result<(), String> {
        let prompt = continuation_prompt(info);
        let raw = msg["content"].as_str().unwrap_or_default();
        let mut input = TruncationInput {
            mode: info.mode.as_deref().unwrap_or("chat_completions"),
            finish: "length",
            stub: info.stub,
            continuation_prompt: &prompt,
            requested: info.requested,
            base: info.base,
            output_limit: info.output_limit,
            window_filled: info.window_filled,
            ..Default::default()
        };
        let row = if tools {
            msg
        } else {
            let visible = super::think_scrubber::strip_think_blocks(&self.scrubber.preview(raw));
            input.repeated = super::repetition_guard::is_repetition_dominated(&visible);
            input.exhausted_thinking =
                visible.trim().is_empty() && !self.scrubber.last_hidden.is_empty();
            json!({"role":"assistant","content":visible})
        };
        let old_len = self.overlay.len();
        let decision = self
            .state
            .recover_from_truncation(row, &mut self.overlay, &input);
        if info.window_filled {
            return Err("insufficient context for continuation".into());
        }
        let cap = match decision {
            TruncationVerdict::RetryTool(cap) => cap,
            TruncationVerdict::ContinueText => boosted_output_cap(
                info.requested,
                self.state.length_retries,
                info.base,
                info.output_limit,
            ),
            TruncationVerdict::CollapsePartial => return Err("response remained truncated".into()),
            _ if tools => return Err("incomplete tool call batch".into()),
            _ if input.exhausted_thinking => {
                return Err("reasoning exhausted the output budget".into())
            }
            _ if input.repeated => return Err("runaway repetition in truncated response".into()),
            _ => return Err("cannot continue truncated response".into()),
        };
        // Do not expose local bookkeeping to custom providers either.
        for row in &mut self.overlay[old_len..] {
            if let Some(map) = row.as_object_mut() {
                map.remove("_length_continuation_fragment");
                map.remove("_length_continuation_nudge");
                map.remove("finish_reason");
            }
        }
        // Without an explicit cap the 4096-token anchor is only an
        // estimate. Do not send it to a model whose limit is smaller.
        let cap = match (info.requested, info.output_limit) {
            (None, Some(limit)) if limit > 0 => cap.min(limit),
            _ => cap,
        };
        self.next = RetryOptions {
            output_cap: Some(cap),
            disable_reasoning: self.state.disable_reasoning,
        };
        Ok(())
    }

    fn join(&self, tail: &str) -> String {
        super::turn_final_response::absorb_continuation_fragments(tail, &self.state.parts, &mut [])
            .0
    }

    pub(crate) fn partial(&self) -> Option<Value> {
        let text = self.join("");
        (!text.trim().is_empty())
            .then(|| json!({"role":"assistant","content":text.trim(),"finish_reason":"length"}))
    }

    pub(crate) fn finish(&mut self, msg: &mut Value) {
        if !self.pending() {
            return;
        }
        if self.state.length_retries > 0 {
            let mut last = self
                .scrubber
                .preview(msg["content"].as_str().unwrap_or_default());
            last.push_str(&self.scrubber.flush());
            let last = super::think_scrubber::strip_think_blocks(&last);
            let answer = self.join(&last);
            if !answer.is_empty() || msg["content"].is_string() {
                msg["content"] = answer.into();
            }
        }
        *self = Self::default();
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct RefusalVerdict {
        action: String,
        result: Option<std::collections::BTreeMap<String, serde_json::Value>>,
        active_system_prompt: serde_json::Value,
    }
}

crate::native::patterns::compiled!(
    THINK_TAG_PATTERN,
    r#"(?i)<(?:think|thinking|reasoning|REASONING_SCRATCHPAD)[^>]*>"#
);

crate::native::inputs::fields! {
    Message {
        content,
        length_continuation_fragment ["_length_continuation_fragment"],
        length_continuation_nudge ["_length_continuation_nudge"],
    }
    Usage {
        output_tokens,
    }
}

pub const MIN_CONTINUATION_HEADROOM: usize = 512;

crate::native::inputs::fields! {
    @module runtime_inputs;
    StopDetails {
        category,
        explanation || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    InterimMsg {
        codex_message_items,
        codex_reasoning_items,
        content || "",
    }
    LastMsg {
        content || "",
        finish_reason,
        reasoning || "",
        role,
    }
}

crate::native::inputs::assign! {
    InterimMsg {
        set_length_continuation_fragment ["_length_continuation_fragment"] => true,
    }
}

crate::native::inputs::checks! {
    InterimMsg {
        has_codex_message_items ["codex_message_items"] truthy,
        has_codex_reasoning_items ["codex_reasoning_items"] truthy,
    }
    LastMsg {
        finish_reason_is_incomplete ["finish_reason"] eq => "incomplete",
        role_is_assistant ["role"] eq => "assistant",
    }
    Message {
        has_length_continuation_fragment ["_length_continuation_fragment"] truthy,
    }
}

crate::native::inputs::normalized! {
    InterimMsg {
        content_strip ["content"] trim false true => "",
    }
}

#[cfg(test)]
mod length_recovery_tests {
    use super::*;
    use crate::agent::turn_response_check::LengthInfo;
    fn fragment(r: &mut LengthRecovery, text: &str, stub: bool) -> Result<(), String> {
        r.retry(
            json!({"role":"assistant","content":text,"reasoning_content":"hidden"}),
            &LengthInfo {
                stub,
                ..Default::default()
            },
            false,
        )
    }
    fn answer(r: &mut LengthRecovery, text: &str) -> String {
        let mut m = json!({"role":"assistant","content":text});
        r.finish(&mut m);
        m["content"].as_str().unwrap().into()
    }
    #[test]
    fn repeated_prefix_removed_only_after_stream_cut() {
        let shared = "語".repeat(32);
        for stub in [true, false] {
            let mut r = LengthRecovery::default();
            fragment(&mut r, &format!("a{shared}"), stub).unwrap();
            let text = answer(&mut r, &format!("{shared}b"));
            assert_eq!(
                text,
                if stub {
                    format!("a{shared}b")
                } else {
                    format!("a{shared}\n{shared}b")
                }
            );
        }
    }
    #[test]
    fn short_overlap_remains() {
        let mut r = LengthRecovery::default();
        let text = "x".repeat(31);
        fragment(&mut r, &text, true).unwrap();
        assert_eq!(answer(&mut r, &text), format!("{text}\n{text}"));
    }
    #[test]
    fn whitespace_at_the_seam_is_preserved() {
        for (a, b, want) in [
            ("one ", "two", "one two"),
            ("one", "\ntwo", "one\ntwo"),
            ("a", "b", "a\nb"),
        ] {
            let mut r = LengthRecovery::default();
            fragment(&mut r, a, false).unwrap();
            assert_eq!(answer(&mut r, b), want);
        }
    }
    #[test]
    fn partial_only_keeps_visible_text() {
        let mut r = LengthRecovery::default();
        fragment(&mut r, "<think>private</think>visible", false).unwrap();
        assert_eq!(
            r.partial().unwrap(),
            json!({"role":"assistant","content":"visible","finish_reason":"length"})
        );
        assert_eq!(
            r.overlay[0],
            json!({"role":"assistant","content":"visible"})
        );
        assert_eq!(r.overlay[1], json!({"role":"user","content":OUTPUT_NUDGE}));
    }
    #[test]
    fn split_hidden_tag_never_becomes_visible() {
        for prefix in ["", "ok"] {
            let mut r = LengthRecovery::default();
            fragment(&mut r, &format!("{prefix}<thi"), false).unwrap();
            let joined = answer(&mut r, "nk>private</think>answer");
            assert!(!joined.contains("private"));
            assert!(joined.ends_with("answer"));
        }
    }
    #[test]
    fn network_hint_differs_from_length_hint() {
        let mut r = LengthRecovery::default();
        fragment(&mut r, "a", true).unwrap();
        assert_eq!(r.overlay[1]["content"], NETWORK_NUDGE);
        assert!(!r.next.disable_reasoning);
    }
    #[test]
    fn dropped_tools_use_a_chunking_hint() {
        let mut r = LengthRecovery::default();
        let info = LengthInfo {
            stub: true,
            dropped_tools: vec!["todo_list".into()],
            ..Default::default()
        };
        r.retry(json!({"content":null}), &info, false).unwrap();
        assert_eq!(r.overlay.len(), 1);
        let hint = r.overlay[0]["content"].as_str().unwrap();
        assert!(hint.contains("todo_list") && hint.contains("smaller"));
    }
    #[test]
    fn empty_length_does_not_invent_assistant_content() {
        let mut r = LengthRecovery::default();
        fragment(&mut r, "", false).unwrap();
        assert_eq!(r.overlay.len(), 1);
        assert_eq!(r.overlay[0]["role"], "user");
        assert!(r.next.disable_reasoning);
        assert!(r.partial().is_none());
        assert_eq!(answer(&mut r, "done"), "done");
        assert!(!r.pending());
        assert_eq!(r.next, RetryOptions::default());
    }
    #[test]
    fn reasoning_only_and_repetition_stop() {
        for text in [
            "<think>private</think>".to_owned(),
            "repeated line\n".repeat(60),
        ] {
            let mut r = LengthRecovery::default();
            assert!(fragment(&mut r, &text, false).is_err());
            assert!(r.partial().is_none());
            assert!(r.overlay.is_empty());
        }
    }
    #[test]
    fn fourth_cut_is_a_single_partial() {
        let mut r = LengthRecovery::default();
        for (i, want) in [8192, 16384, 32768].iter().enumerate() {
            fragment(&mut r, &i.to_string(), false).unwrap();
            assert_eq!(r.next.output_cap, Some(*want));
        }
        assert!(fragment(&mut r, "3", false).is_err());
        assert_eq!(r.partial().unwrap()["content"], "0\n1\n2\n3");
    }
    #[test]
    fn no_room_keeps_visible_text_but_no_nudge() {
        let mut r = LengthRecovery::default();
        let info = LengthInfo {
            window_filled: true,
            ..Default::default()
        };
        assert!(r.retry(json!({"content":"ok"}), &info, false).is_err());
        assert_eq!(r.partial().unwrap()["content"], "ok");
        assert!(!r.overlay.iter().any(|m| m["role"] == "user"));
    }
    #[test]
    fn implicit_anchor_respects_small_output_limit() {
        for tools in [true, false] {
            let mut r = LengthRecovery::default();
            let row = if tools {
                json!({"tool_calls":[{}]})
            } else {
                json!({"content":"x"})
            };
            r.retry(
                row,
                &LengthInfo {
                    output_limit: Some(1024),
                    ..Default::default()
                },
                tools,
            )
            .unwrap();
            assert_eq!(r.next.output_cap, Some(1024));
        }
    }
    #[test]
    fn bounded_cap_and_saturation() {
        assert_eq!(boosted_output_cap(Some(500), 1, Some(200), None), 500);
        assert_eq!(boosted_output_cap(Some(4096), 1, None, Some(6000)), 6000);
        assert_eq!(boosted_output_cap(Some(8000), 1, None, Some(8000)), 8000);
        assert_eq!(boosted_output_cap(Some(20000), 3, None, None), 40000);
        assert_eq!(boosted_output_cap(Some(u64::MAX), 99, None, None), u64::MAX);
    }
    #[test]
    fn no_transient_cap_or_reasoning_override_leaks() {
        let options = json!({"max_completion_tokens":100,"reasoning_effort":"high"});
        let mut body = options.clone();
        RetryOptions {
            output_cap: Some(200),
            disable_reasoning: true,
        }
        .apply(&mut body, &options);
        assert_eq!(body, json!({"max_completion_tokens":200}));
        assert_eq!(options["reasoning_effort"], "high");
        assert_eq!(options["max_completion_tokens"], 100);
    }
    #[test]
    fn compat_controls_retry_parameter() {
        let retry = RetryOptions {
            output_cap: Some(1000),
            disable_reasoning: false,
        };
        let mut body = json!({});
        retry.apply(
            &mut body,
            &json!({"model_override":{"max_tokens_param":"max_completion_tokens"}}),
        );
        assert_eq!(body, json!({"max_completion_tokens":1000}));
        let mut other = json!({});
        retry.apply(
            &mut other,
            &json!({"model_override":{"unsupported_params":["max_tokens"]}}),
        );
        assert_eq!(other, json!({}));
    }
    #[test]
    fn incomplete_batch_never_enters_overlay() {
        let mut r = LengthRecovery::default();
        for i in 0..5 {
            let msg = json!({"tool_calls":[{"function":{"arguments":"secret"}}]});
            let result = r.retry(msg, &LengthInfo::default(), true);
            assert_eq!(result.is_ok(), i < 4);
            assert!(r.overlay.is_empty());
            assert!(r.partial().is_none());
        }
    }
}
