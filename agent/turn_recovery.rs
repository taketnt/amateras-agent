//! Turn recovery policy. Decisions never trigger inference, authentication or network activity.
use super::error_classifier::{ClassifiedError, FailoverReason};
use super::turn_recovery_codex::codex_soft_failure_error;
use super::turn_truncation::collapse_continuation_trail;
use serde_json::{json, Value};

pub fn image_error_max_dimension(message: &str) -> Option<u32> {
    let text = message.to_lowercase();
    let dimension = if text.contains("patches after processing") {
        let raw = text.split_once("exceeding the limit of")?.1.trim_start();
        let digits: String = raw.chars().take_while(char::is_ascii_digit).collect();
        if !(2..=7).contains(&digits.len()) {
            return None;
        }
        digits.parse::<u32>().ok()?.isqrt() * 32
    } else {
        if !text.contains("image") || !text.contains("dimension") {
            return None;
        }
        let raw = text
            .split_once("max allowed size")?
            .1
            .split_once(':')?
            .1
            .trim_start();
        let digits: String = raw.chars().take_while(char::is_ascii_digit).collect();
        if !(3..=5).contains(&digits.len())
            || !raw[digits.len()..].trim_start().starts_with("pixel")
        {
            return None;
        }
        digits.parse::<u32>().ok()?
    };
    (512..=8000).contains(&dimension).then_some(dimension)
}

pub fn validate_response_shape(
    mode: &str,
    response: &Value,
    transport_valid: bool,
) -> (bool, Vec<String>) {
    if transport_valid {
        return (false, vec![]);
    }
    let detail = if response.is_null() {
        "response is None"
    } else if mode == "codex_responses" {
        let status = response["status"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if matches!(status.as_str(), "failed" | "cancelled") {
            let error = codex_soft_failure_error(response);
            let message = error["message"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Responses API returned status '{status}'"));
            return (true, vec![format!("response.status={status}: {message}")]);
        }
        if response["output_text"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        {
            return (false, vec![]);
        }
        "response.output is empty"
    } else if mode == "anthropic_messages" {
        "response.content invalid (not a non-empty list)"
    } else if mode == "bedrock_converse" {
        "Bedrock response invalid (no output or choices)"
    } else if response.get("choices").is_none() {
        "response has no 'choices' attribute"
    } else if response["choices"].is_null() {
        "response.choices is None"
    } else {
        "response.choices is empty"
    };
    (true, vec![detail.into()])
}

pub fn failure_hint_for(code: Option<u16>, duration: f64) -> String {
    match code {
        Some(524) => format!("upstream provider timed out (Cloudflare 524, {duration:.0}s)"),
        Some(504) => format!("upstream gateway timeout (504, {duration:.0}s)"),
        Some(429) => "rate limited by upstream provider (429)".into(),
        Some(n @ (500 | 502)) => format!("upstream server error ({n}, {duration:.0}s)"),
        Some(n @ (503 | 529)) => format!("upstream provider overloaded ({n})"),
        Some(n) => format!("upstream error (code {n}, {duration:.0}s)"),
        None if duration < 10.0 => format!("fast response ({duration:.1}s) — likely rate limited"),
        None if duration > 60.0 => {
            format!("slow response ({duration:.0}s) — likely upstream timeout")
        }
        None => format!("response time {duration:.1}s"),
    }
}

pub fn describe_invalid_response(response: &Value, duration: f64) -> (String, String, String) {
    let e = &response["error"];
    let message = e["message"]
        .as_str()
        .or_else(|| e.as_str())
        .or_else(|| response["message"].as_str())
        .unwrap_or("Unknown");
    let name = e["metadata"]["provider_name"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| response["model"].as_str().map(|m| format!("model={m}")))
        .unwrap_or_else(|| "Unknown".into());
    let code = e["code"]
        .as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .or_else(|| e["code"].as_str()?.parse().ok());
    (message.into(), name, failure_hint_for(code, duration))
}

pub fn settle_delivered_partial(
    messages: &mut Vec<Value>,
    idx: Option<usize>,
    visible_stream: &str,
    join_visible: impl FnOnce(&[(String, bool)]) -> String,
) -> String {
    let collapsed = collapse_continuation_trail(messages, idx, "error", None, join_visible);
    if visible_stream.trim().is_empty() {
        collapsed
    } else {
        visible_stream.trim().into()
    }
}

pub fn with_delivered_partial(answer: &str, summary: &str, delivered: &str) -> (String, bool) {
    let partial = delivered.trim();
    if partial.is_empty() || partial == summary.trim() {
        (answer.into(), false)
    } else {
        (format!("{partial}\n\n{answer}"), true)
    }
}

fn limited(reason: FailoverReason) -> bool {
    matches!(
        reason,
        FailoverReason::RateLimit | FailoverReason::Billing | FailoverReason::UpstreamRateLimit
    )
}

pub fn failed_turn_result(
    error: &ClassifiedError,
    messages: &[Value],
    api_calls: u32,
    answer: &str,
    safe_summary: &str,
    visible_stream: &str,
    tools_may_have_run: bool,
) -> Value {
    let (text, partial) = with_delivered_partial(answer, safe_summary, visible_stream);
    let mut result = json!({"final_response":text,"messages":messages,"api_calls":api_calls,"failed":true,
        "error":safe_summary,"completed":false,"failure_reason":error.reason.as_str(),
        "failure_retryable":error.retryable && !tools_may_have_run});
    if partial {
        result["partial"] = json!(true);
    }
    if tools_may_have_run {
        result["tools_may_have_run"] = json!(true);
    } else if limited(error.reason) {
        if let Some(at) = error.error_context["reset_at"].as_f64() {
            result["failure_resets_at"] = json!(at);
        }
    }
    result
}

#[derive(Default, Debug)]
pub struct RetryState {
    pub retries: u32,
    pub compression_attempts: u32,
    pub fast_edge_retry_used: bool,
    pub auth_failover_attempted: bool,
    reasoning_visit: Option<u64>,
    clamped_visit: Option<u64>,
    dropped_visit: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub enum Recovery {
    Fallthrough,
    CompressionDisabled,
    CompressLongContext(u64),
    ConsiderFallback,
    AdjustOutput(u64),
    DropEffort,
    ClampEffort(String),
    OmitReasoningDisable,
    Stop,
    RetryWithoutReplay,
}

#[derive(Default)]
pub struct Evidence {
    pub compression_disabled: bool,
    pub max_compression_attempts: u32,
    pub context_length: u64,
    pub wrapped_output_cap: Option<u64>,
    pub fallback_available: bool,
    pub pool_may_recover: bool,
    pub tools_may_have_run: bool,
    pub interrupted: bool,
}

impl RetryState {
    pub fn compute_error_backoff(
        &mut self,
        retry_after: Option<f64>,
        adaptive_delay: Option<f64>,
        attended_edge_error: bool,
        jitter: f64,
    ) -> f64 {
        let factor = 1.0 + 0.5 * jitter.clamp(0.0, 1.0);
        if attended_edge_error && adaptive_delay.is_none() && !self.fast_edge_retry_used {
            self.fast_edge_retry_used = true;
            return 0.5 * factor;
        }
        if let Some(t) = retry_after.filter(|n| n.is_finite() && *n >= 0.0) {
            return t.min(600.0);
        }
        if let Some(t) = adaptive_delay.filter(|n| n.is_finite() && *n >= 0.0) {
            return t;
        }
        (2.0 * 2f64.powi(self.retries.saturating_sub(1).min(6) as i32)).min(60.0) * factor
    }

    pub fn recover_reasoning_rejection(
        &mut self,
        visit: u64,
        sent: &Value,
        allowed_effort: Option<&str>,
    ) -> Recovery {
        if self.reasoning_visit == Some(visit) {
            if self.clamped_visit != Some(visit)
                || self.dropped_visit == Some(visit)
                || !sent.is_object()
            {
                return Recovery::Fallthrough;
            }
            self.dropped_visit = Some(visit);
            return Recovery::DropEffort;
        }
        self.reasoning_visit = Some(visit);
        if sent["enabled"] != false
            && sent["effort"]
                .as_str()
                .is_some_and(|v| !v.is_empty() && v != "none")
        {
            if let Some(level) = allowed_effort.filter(|s| !s.is_empty() && sent["effort"] != *s) {
                self.clamped_visit = Some(visit);
                return Recovery::ClampEffort(level.into());
            }
            return Recovery::DropEffort;
        }
        Recovery::OmitReasoningDisable
    }

    pub fn route_classified_error(&mut self, error: &ClassifiedError, e: &Evidence) -> Recovery {
        use FailoverReason::*;
        if e.interrupted || e.tools_may_have_run {
            return Recovery::Stop;
        }
        let reason = error.reason;
        if e.compression_disabled
            && matches!(reason, ContextOverflow | LongContextTier | PayloadTooLarge)
        {
            return Recovery::CompressionDisabled;
        }
        if reason == LongContextTier {
            self.compression_attempts = self.compression_attempts.saturating_add(1);
            if self.compression_attempts <= e.max_compression_attempts {
                return Recovery::CompressLongContext(e.context_length.min(200000));
            }
        }
        if reason == RateLimit {
            if let Some(cap) = e.wrapped_output_cap {
                return Recovery::AdjustOutput(cap);
            }
        }
        if error.error_context["hook_declines_fallback"] == true || !e.fallback_available {
            return Recovery::Fallthrough;
        }
        if (limited(reason) || matches!(reason, Timeout | Overloaded) && self.retries >= 2)
            && (reason == UpstreamRateLimit || !e.pool_may_recover)
        {
            return Recovery::ConsiderFallback;
        }
        if error.is_auth() && error.should_fallback && !self.auth_failover_attempted {
            self.auth_failover_attempted = true;
            return Recovery::ConsiderFallback;
        }
        Recovery::Fallthrough
    }
    pub fn fallback_activated(&mut self) {
        self.retries = 0;
        self.compression_attempts = 0;
    }
}

/// Request-specific evidence. The only possible values reflected into
/// another request are a smaller integer or a known reasoning level.
#[derive(Default, Debug)]
pub(crate) struct RequestEvidence {
    pub stream: super::chat_completion_helpers::StreamRepair,
    pub output_cap: Option<u64>,
    pub affordable: Option<u64>,
    pub output_error: bool,
    pub window: Option<usize>,
    pub payload: Option<super::turn_overflow::PayloadLimit>,
    pub sent_effort: Option<String>,
    pub allowed_effort: Option<String>,
    wire: WireRepair,
    audio_budget: Option<f64>,
    pub stale_codex: bool,
    pub stale_thinking: bool,
}

fn output_key(request: &Value) -> Option<&'static str> {
    ["max_completion_tokens", "max_tokens", "max_output_tokens"]
        .into_iter()
        .find(|k| request[*k].is_u64())
}
fn lower_cap(request: &Value, cap: u64) -> Option<u64> {
    let current = request[output_key(request)?].as_u64()?;
    (cap > 0 && cap < current).then_some(cap)
}

fn has_codex_replay(request: &Value) -> bool {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|m| {
            m["role"] == "assistant"
                && m["codex_reasoning_items"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty())
        })
}

fn signed_block(v: &Value) -> bool {
    matches!(v["type"].as_str(), Some("thinking" | "redacted_thinking"))
}

fn has_signed_replay(request: &Value) -> bool {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "assistant")
        .any(|m| {
            [
                &m["content"],
                &m["reasoning_details"],
                &m["_anthropic_content_blocks"],
                &m["provider_data"]["anthropic_content_blocks"],
                &m["anthropic_content_blocks"],
            ]
            .into_iter()
            .any(|field| field.as_array().is_some_and(|a| a.iter().any(signed_block)))
        })
}

impl RequestEvidence {
    pub fn collect(error: &ClassifiedError, request: &Value, options: &Value) -> Self {
        use super::{model_metadata, reasoning_effort};
        use FailoverReason::*;
        let mut e = Self::default();
        let msg = &error.message;
        if matches!(error.status_code, Some(400 | 413 | 422))
            && matches!(
                error.reason,
                FormatError | PayloadTooLarge | Unknown | ContextOverflow
            )
            && super::audio_eviction_policy::is_audio_too_large_error(
                error.error_context["code"].as_str().unwrap_or_default(),
                msg,
            )
        {
            if let Some(rows) = request["messages"].as_array() {
                e.audio_budget = super::audio_eviction_policy::AudioBudget::default()
                    .recovery_budget(rows, &Default::default());
            }
            return e;
        }
        if error.reason == PayloadTooLarge && matches!(error.status_code, Some(400 | 413)) {
            e.payload = super::turn_overflow::PayloadLimit::from_request(request, msg);
        }
        if error.reason == Billing && error.status_code == Some(402) {
            e.affordable = super::auxiliary_client::affordable_max_tokens_from_error(msg)
                .and_then(|cap| lower_cap(request, cap));
        }
        if matches!(
            error.reason,
            ContextOverflow | FormatError | Unknown | ServerError
        ) && matches!(
            error.status_code,
            None | Some(400 | 413 | 422 | 500 | 502 | 503)
        ) {
            e.output_error = model_metadata::is_output_cap_error(msg);
            if let Some(available) = model_metadata::parse_available_output_tokens_from_error(msg) {
                e.output_error = true;
                let cap = super::turn_overflow::clamp_output_cap(
                    available,
                    options["context_length"].as_u64().unwrap_or(0),
                    model_metadata::request_input(request, options) as u64,
                );
                e.output_cap = lower_cap(request, cap);
            } else if !e.output_error {
                e.window = super::compaction::policy::stated_window(msg);
            }
        }
        if error.reason == ReasoningMandatory && error.status_code == Some(400) {
            if let Some(sent) = request["reasoning_effort"]
                .as_str()
                .or_else(|| {
                    if request["reasoning"]["enabled"] == false {
                        Some("none")
                    } else {
                        request["reasoning"]["effort"].as_str()
                    }
                })
                .filter(|s| !s.is_empty() && s.len() <= 32)
            {
                let sent = sent.to_ascii_lowercase();
                let entry = options["profile"]["supported_reasoning_efforts"].as_array();
                let choices = reasoning_effort::rejection_listed_efforts(msg)
                    .into_iter()
                    .filter(|level| reasoning_effort::OPENAI_COMPAT_WIRE_EFFORTS.contains(level))
                    .filter(|level| entry.is_none_or(|items| items.iter().any(|v| v == level)))
                    .collect::<Vec<_>>();
                let clamped = reasoning_effort::clamp_effort(&sent, &choices, None);
                if clamped != sent && choices.contains(&clamped.as_str()) && sent != "none" {
                    e.allowed_effort = Some(clamped);
                }
                if reasoning_effort::EFFORT_LADDER.contains(&sent.as_str()) {
                    e.sent_effort = Some(sent);
                }
            }
        }
        e.wire = WireRepair::collect(error, request, options);
        e.stale_codex = error.reason == InvalidEncryptedContent
            && options["api_mode"] == "codex_responses"
            && has_codex_replay(request);
        e.stale_thinking = error.reason == ThinkingSignature
            && options["api_mode"] == "anthropic_messages"
            && has_signed_replay(request);
        e
    }
}

/// Scoped to one turn. Only modify a prepared request, never the durable
/// transcript or the host's configuration.
#[derive(Default)]
pub struct RetryPatch {
    pub(crate) probe_nonstream: bool,
    stream: super::chat_completion_helpers::StreamRepair,
    pub(crate) tools: Option<std::sync::Arc<[Value]>>,
    pub(crate) payload: super::turn_overflow::PayloadRecovery,
    output_cap: Option<u64>,
    effort: Option<String>,
    omit_effort: bool,
    omit_codex: bool,
    omit_thinking: bool,
    audio_budget: Option<f64>,
    wire: WireRepair,
}
impl RetryPatch {
    /// The complete host-selected list for this attempt. None means provider defaults.
    pub fn tool_definitions(&self) -> Option<&[Value]> {
        self.tools.as_deref()
    }
    pub fn apply(&self, request: &mut Value) {
        use super::chat_completion_helpers::StreamRepair;
        if self.probe_nonstream {
            if let Some(obj) = request.as_object_mut() {
                obj.remove("stream");
                obj.remove("stream_options");
            }
        } else if self.stream != StreamRepair::None && request["stream"] == true {
            if let Some(obj) = request.as_object_mut() {
                obj.remove("stream_options");
                if self.stream == StreamRepair::NonStreaming {
                    obj.insert("stream".into(), Value::Bool(false));
                }
            }
        }
        if let Some(limit) = self.output_cap {
            if let Some(k) = output_key(request) {
                if request[k].as_u64().is_some_and(|old| old > limit) {
                    request[k] = json!(limit);
                }
            }
        }
        if self.omit_effort {
            if let Some(o) = request.as_object_mut() {
                o.remove("reasoning_effort");
                if let Some(reasoning) = o.get_mut("reasoning").and_then(Value::as_object_mut) {
                    reasoning.remove("effort");
                    if reasoning.get("enabled") == Some(&Value::Bool(false)) {
                        reasoning.remove("enabled");
                    }
                    if reasoning.is_empty() {
                        o.remove("reasoning");
                    }
                }
            }
        } else if let Some(level) = &self.effort {
            if request["reasoning_effort"].is_string() {
                request["reasoning_effort"] = json!(level);
            } else if request["reasoning"]["effort"].is_string() {
                request["reasoning"]["effort"] = json!(level);
            }
        }
        if let Some(n) = self.audio_budget {
            if let Some(rows) = request.get_mut("messages").and_then(Value::as_array_mut) {
                super::audio_eviction_policy::AudioBudget::new(n)
                    .retire_outbound_audio(rows, &Default::default());
            }
        }
        self.wire.apply(request);
        if !self.omit_codex && !self.omit_thinking {
            return;
        }
        for m in request
            .get_mut("messages")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if m["role"] != "assistant" {
                continue;
            }
            if self.omit_codex {
                if let Some(fields) = m.as_object_mut() {
                    fields.remove("codex_reasoning_items");
                }
            }
            if self.omit_thinking {
                super::anthropic_thinking_replay::strip_rejected_thinking(m, None);
                for path in [
                    "/content",
                    "/anthropic_content_blocks",
                    "/provider_data/anthropic_content_blocks",
                ] {
                    if let Some(parts) = m.pointer_mut(path).and_then(Value::as_array_mut) {
                        parts.retain(|v| !signed_block(v));
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Repairs {
    pub patch: RetryPatch,
    affordable_used: bool,
    reductions: u8,
}
impl Repairs {
    pub fn correct(&mut self, e: &RequestEvidence, state: &mut RetryState) -> Option<&'static str> {
        use super::chat_completion_helpers::StreamRepair;
        match e.stream {
            StreamRepair::OmitUsage if self.patch.stream == StreamRepair::None => {
                self.patch.stream = e.stream;
                return Some("stream_options");
            }
            StreamRepair::NonStreaming if self.patch.stream != StreamRepair::NonStreaming => {
                self.patch.stream = e.stream;
                return Some("stream_unavailable");
            }
            _ => {}
        }
        if let Some(n) = e.audio_budget.filter(|_| self.patch.audio_budget.is_none()) {
            self.patch.audio_budget = Some(n);
            return Some("audio_budget");
        }
        if let Some(n) = e.affordable.filter(|_| !self.affordable_used) {
            self.affordable_used = true;
            self.patch.output_cap = Some(n);
            return Some("credit_limit");
        }
        if let Some(n) = e.output_cap.filter(|_| self.reductions < 3) {
            self.reductions += 1;
            self.patch.output_cap = Some(n);
            return Some("output_limit");
        }
        if e.stale_codex && !self.patch.omit_codex {
            self.patch.omit_codex = true;
            return Some("codex_replay");
        }
        if e.stale_thinking && !self.patch.omit_thinking {
            self.patch.omit_thinking = true;
            return Some("thinking_signature");
        }
        if let Some(key) = self.patch.wire.merge(&e.wire) {
            return Some(key);
        }
        if let Some(sent) = &e.sent_effort {
            match state.recover_reasoning_rejection(
                0,
                &json!({"effort":sent}),
                e.allowed_effort.as_deref(),
            ) {
                Recovery::ClampEffort(level) => {
                    self.patch.effort = Some(level);
                    return Some("reasoning_level");
                }
                Recovery::DropEffort | Recovery::OmitReasoningDisable => {
                    self.patch.omit_effort = true;
                    self.patch.effort = None;
                    return Some("reasoning_default");
                }
                _ => {}
            }
        }
        None
    }
    pub fn accepted(&mut self) {
        self.patch.output_cap = None;
        self.patch.wire.accepted();
        self.reductions = 0;
        self.affordable_used = false;
    }
}

/// Only known, actually transmitted fields can become repair targets.
/// A server-supplied string is never used as an arbitrary JSON path.
#[derive(Default, Debug)]
struct WireRepair {
    rejected: std::collections::BTreeSet<&'static str>,
    grammar: bool,
    context_management: bool,
    images: Option<ImageRejection>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageRejection {
    Unsupported,
    Corrupt,
}

fn can_send_text(rows: &[Value]) -> bool {
    // Do not remove the user's entire current question. A tool-only
    // image has a separate placeholder, preserving its call/result pair.
    rows.iter()
        .rev()
        .find(|m| m["role"] == "user")
        .is_some_and(|m| {
            m["content"].as_str().is_some_and(|s| !s.trim().is_empty())
                || m["content"].as_array().is_some_and(|parts| {
                    parts.iter().any(|part| {
                        let text = if matches!(part["type"].as_str(), Some("text" | "input_text")) {
                            part["text"].as_str()
                        } else {
                            part.as_str()
                        };
                        text.is_some_and(|s| !s.trim().is_empty())
                    })
                })
        })
}

impl WireRepair {
    fn collect(error: &ClassifiedError, request: &Value, options: &Value) -> Self {
        use super::{compaction::native_compaction, message_sanitization as clean};
        use FailoverReason::*;
        let mut result = Self::default();
        if !matches!(error.status_code, None | Some(400 | 422))
            || !matches!(
                error.reason,
                FormatError
                    | Unknown
                    | ThinkingSignature
                    | LlamaCppGrammarPattern
                    | ReasoningMandatory
                    | MultimodalToolContentUnsupported
                    | ImageCorrupt
            )
        {
            return result;
        }
        let rows = request["messages"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if matches!(
            error.reason,
            ImageCorrupt | MultimodalToolContentUnsupported | FormatError | Unknown
        ) && clean::messages_carry_images(rows)
            && can_send_text(rows)
        {
            result.images = if clean::looks_like_corrupt_image_rejection(&error.message)
                || error.reason == ImageCorrupt
            {
                Some(ImageRejection::Corrupt)
            } else if clean::looks_like_image_content_rejection(&error.message)
                || error.reason == MultimodalToolContentUnsupported
            {
                Some(ImageRejection::Unsupported)
            } else {
                None
            };
        }
        if error.reason == ThinkingSignature
            && options["api_mode"] != "anthropic_messages"
            && rows
                .iter()
                .any(|m| m["role"] == "assistant" && m.get("reasoning_details").is_some())
        {
            result.rejected.insert("reasoning_details");
        }
        result
            .rejected
            .extend(clean::rejected_reasoning_fields(&error.message, rows));
        result.context_management = options["api_mode"] == "codex_responses"
            && request.get("context_management").is_some()
            && native_compaction::is_native_compaction_rejection(&error.message, error.status_code);
        if error.reason == LlamaCppGrammarPattern {
            if let Some(tools) = request["tools"].as_array() {
                result.grammar =
                    crate::tools::schema_sanitizer::strip_pattern_and_format(&mut tools.clone())
                        > 0;
            }
        }
        result
    }
    fn merge(&mut self, other: &Self) -> Option<&'static str> {
        if other.images.is_some() && self.images.is_none() {
            self.images = other.images;
            return Some("text_only");
        }
        let before = self.rejected.len();
        self.rejected.extend(&other.rejected);
        if self.rejected.len() > before {
            return Some("reasoning_fields");
        }
        if other.context_management && !self.context_management {
            self.context_management = true;
            return Some("context_management");
        }
        if other.grammar && !self.grammar {
            self.grammar = true;
            return Some("schema_grammar");
        }
        None
    }
    fn accepted(&mut self) {
        if self.images == Some(ImageRejection::Corrupt) {
            self.images = None
        }
    }
    fn apply(&self, request: &mut Value) {
        if self.context_management {
            if let Some(map) = request.as_object_mut() {
                map.remove("context_management");
            }
        }
        if self.grammar {
            if let Some(tools) = request.get_mut("tools").and_then(Value::as_array_mut) {
                crate::tools::schema_sanitizer::strip_pattern_and_format(tools);
            }
        }
        if self.images.is_none() && self.rejected.is_empty() {
            return;
        }
        if let Some(rows) = request.get_mut("messages").and_then(Value::as_array_mut) {
            if self.images.is_some() && can_send_text(rows) {
                super::message_sanitization::strip_request_images(rows, || {});
            }
            for row in rows.iter_mut().filter(|v| v["role"] == "assistant") {
                if let Some(o) = row.as_object_mut() {
                    for key in &self.rejected {
                        o.remove(*key);
                    }
                }
            }
        }
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ClassifiedErrorVerdict {
        action: String,
        result: Option<std::collections::BTreeMap<String, serde_json::Value>>,
        status_code: Option<i64>,
        messages: Vec<std::collections::BTreeMap<String, serde_json::Value>>,
        active_system_prompt: serde_json::Value,
        conversation_history: serde_json::Value,
        retry_count: i64,
        max_retries: i64,
        compression_attempts: i64,
        provider_overflow_recovery_pending: bool,
        is_rate_limited: bool,
        wrapped_output_cap_budget: Option<i64>,
        is_zai_coding_overload: bool,
    }
}

pub const ORDERED_STREAM_DROP_MARKERS: &[&str] = &[
    "connection lost",
    "connection reset",
    "connection closed",
    "network connection",
    "network error",
    "terminated",
];

pub fn lookup_zai_policy_notes(key: &str) -> Option<&'static str> {
    match key {
        "zai_coding_overload_long" => Some(" (Z.AI Coding overload adaptive long backoff)"),
        "zai_coding_overload_short" => Some(" (Z.AI Coding overload short retry)"),
        _ => None,
    }
}

pub fn lookup_welcome_surface_kinds(key: &str) -> Option<&'static str> {
    match key {
        "rate_limited" => Some("rate_limited"),
        "at_capacity" | "admission_closed" => Some("at_capacity"),
        "model_not_free" | "feature_not_free" => Some("model_not_free"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    ApiKwargs {
        messages,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        interrupted,
    }
}

pub const LONG_CONTEXT_TIER_CAP: usize = 200000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Ctx {
        welcome_refusal,
        welcome_route,
    }
    ErrorContext {
        reset_at,
    }
}

crate::native::inputs::required! {
    Clamped {
        effort,
    }
    Result {
        final_response,
        partial,
    }
    Sent {
        effort,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Message {
        reasoning_details ["reasoning_details"],
    }
    Text {
        dimension ["dimension"],
        image ["image"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Refusal {
        alternates || [],
    }
    Sent {
        effort,
        enabled,
    }
}

crate::native::inputs::edits! {
    Message {
        pop_reasoning_details remove ["reasoning_details"] => null,
    }
}

crate::native::inputs::assign! {
    Result {
        set_failure_resets_at ["failure_resets_at"],
        set_final_response ["final_response"],
        set_free_tier ["free_tier"],
        set_partial ["partial"] => true,
    }
}

crate::native::inputs::checks! {
    Refusal {
        reason_is_model_not_free ["reason"] eq => "model_not_free",
    }
    Sent {
        enabled_is_not_false ["enabled"] ne => false,
    }
}

#[cfg(test)]
mod provider_wire_tests {
    use super::*;
    use crate::agent::turn_api_error::ProviderFailure;
    fn repair(code: u16, msg: &str, r: &Value, mode: &str) -> (Option<&'static str>, RetryPatch) {
        let f = ProviderFailure::classify(
            &json!({"status_code":code,"message":msg}),
            r,
            &json!({"api_mode":mode}),
            0.,
        );
        let mut repairs = Repairs::default();
        let action = repairs.correct(&f.repair, &mut RetryState::default());
        (action, repairs.patch)
    }
    fn image_request() -> Value {
        json!({"messages":[{"role":"user","content":[{"type":"text","text":"question"},{"type":"image_url","image_url":"image"}]},
                {"role":"assistant","tool_calls":[{"id":"a"}]},
                {"role":"tool","tool_call_id":"a","content":[{"type":"image","source":{}}]}]})
    }
    #[test]
    fn unsupported_images_preserve_text_and_result_pairs() {
        for reason in [
            "image_url is not supported",
            "model does not support images",
            "only text content type is supported",
            "failed to decode image",
        ] {
            let r = image_request();
            let (action, patch) = repair(400, reason, &r, "chat_completions");
            assert_eq!(action, Some("text_only"), "{reason}");
            let mut sent = r.clone();
            patch.apply(&mut sent);
            assert_eq!(
                sent["messages"][0]["content"],
                json!([{"type":"text","text":"question"}])
            );
            assert_eq!(sent["messages"][1], r["messages"][1]);
            assert_eq!(sent["messages"][2]["tool_call_id"], "a");
            assert!(sent["messages"][2]["content"].is_string());
            assert_eq!(r, image_request());
            assert_eq!(repair(400, reason, &sent, "").0, None);
        }
    }
    #[test]
    fn image_only_prompt_must_not_disappear() {
        for content in [
            json!([{"type":"image"}]),
            json!([{"type":"text","text":" "},{"type":"image"}]),
            Value::Null,
            json!(""),
        ] {
            let mut r = image_request();
            r["messages"][0]["content"] = content;
            assert_eq!(repair(400, "model does not support images", &r, "").0, None);
        }
    }
    #[test]
    fn rejected_fields_cannot_target_unrelated_data() {
        let r = json!({"messages":[{"role":"assistant","content":"ok","reasoning_content":"a","reasoning":"b","reasoning_details":[1],"tool_calls":[{"id":"z"}]},{"role":"user","reasoning":"unchanged"}]});
        for (msg, keep) in [
            ("use one reasoning field per message", true),
            ("unknown field messages[0].reasoning_details", true),
            ("unknown field reasoning_content", false),
        ] {
            let (key, patch) = repair(400, msg, &r, "");
            assert_eq!(key, Some("reasoning_fields"), "{msg}");
            let mut sent = r.clone();
            patch.apply(&mut sent);
            let a = &sent["messages"][0];
            assert_eq!(a.get("reasoning_content").is_some(), keep);
            assert!(a.get("reasoning").is_none() && a.get("reasoning_details").is_none());
            assert_eq!(a["tool_calls"], r["messages"][0]["tool_calls"]);
            assert_eq!(a["content"], "ok");
            assert_eq!(sent["messages"][1], r["messages"][1]);
        }
        for msg in [
            "unknown field messages[0].tool_calls",
            "unknown field content",
            "reasoning_content",
            "unknown field other_reasoning_content",
        ] {
            assert_eq!(repair(400, msg, &r, "").0, None, "{msg}");
        }
    }
    #[test]
    fn policy_denial_never_becomes_a_format_retry() {
        for code in [401, 403, 404, 429, 500, 502, 503] {
            for msg in [
                "model does not support images",
                "unknown field reasoning_content",
                "json-schema-to-grammar",
                "unexpected context_management",
            ] {
                let mut req = image_request();
                req["messages"][1]["reasoning_content"] = json!("x");
                req["context_management"] = json!([{}]);
                assert_eq!(repair(code, msg, &req, "codex_responses").0, None);
            }
        }
        let req = image_request();
        let e = ProviderFailure::classify(
            &json!({"status_code":400,"prompt_blocked":true,"message":"image content is not supported"}),
            &req,
            &Value::Null,
            0.,
        );
        assert_eq!(
            Repairs::default().correct(&e.repair, &mut RetryState::default()),
            None
        );
    }
    #[test]
    fn signature_rejection_removes_assistant_mirrors() {
        let blocks = json!([{"type":"thinking","signature":"sig","thinking":"private"}]);
        for carrier in [
            "anthropic_content_blocks",
            "_anthropic_content_blocks",
            "reasoning_details",
        ] {
            let mut req = json!({"messages":[{"role":"assistant","content":"ok",carrier:blocks}]});
            let (action, patch) = repair(
                400,
                "invalid thinking signature",
                &req,
                "anthropic_messages",
            );
            assert_eq!(action, Some("thinking_signature"), "{carrier}");
            patch.apply(&mut req);
            assert_eq!(
                req["messages"][0],
                json!({"role":"assistant","content":"ok"})
            );
        }
    }
    #[test]
    fn non_native_signature_only_suppresses_reasoning_details() {
        let mut r = json!({"messages":[{"role":"assistant","reasoning_details":[{}],"content":"visible","reasoning_content":"kept"}]});
        let (key, patch) = repair(400, "invalid thinking signature", &r, "chat_completions");
        assert_eq!(key, Some("reasoning_fields"));
        patch.apply(&mut r);
        assert!(r["messages"][0].get("reasoning_details").is_none());
        assert_eq!(r["messages"][0]["reasoning_content"], "kept");
    }
    #[test]
    fn native_compaction_requires_both_mode_and_sent_field() {
        let msg = "unknown context_management";
        let mut r = json!({"context_management":[{"type":"compaction","compact_threshold":100}],"messages":[{"role":"user","content":"go"}]});
        assert_eq!(repair(400, msg, &r, "chat_completions").0, None);
        assert_eq!(repair(400, "unrelated", &r, "codex_responses").0, None);
        let (action, patch) = repair(400, msg, &r, "codex_responses");
        assert_eq!(action, Some("context_management"));
        patch.apply(&mut r);
        assert!(r.get("context_management").is_none());
        assert_eq!(repair(400, msg, &r, "codex_responses").0, None);
        assert_eq!(r["messages"][0]["content"], "go");
    }
    #[test]
    fn grammar_repair_does_not_rewrite_parameter_names_or_values() {
        let params = json!({"type":"object","properties":{"pattern":{"type":"string","pattern":"[a-z]+","format":"email","enum":["a","b"]},"format":{"type":"string"}},"required":["pattern"]});
        let plain = json!({"name":"example","parameters":params});
        for tool in [plain.clone(), json!({"type":"function","function":plain})] {
            let mut r = json!({"tools":[tool],"messages":[{"role":"user","content":"pattern"}]});
            let (action, patch) =
                repair(400, "json-schema-to-grammar error", &r, "chat_completions");
            assert_eq!(action, Some("schema_grammar"));
            patch.apply(&mut r);
            let tool = &r["tools"][0];
            let p = if tool.get("function").is_some() {
                &tool["function"]["parameters"]
            } else {
                &tool["parameters"]
            };
            assert_eq!(
                p["properties"]["pattern"],
                json!({"type":"string","enum":["a","b"]})
            );
            assert_eq!(p["properties"]["format"]["type"], "string");
            assert_eq!(p["required"], json!(["pattern"]));
            assert_eq!(r["messages"][0]["content"], "pattern");
            assert_eq!(repair(400, "json-schema-to-grammar error", &r, "").0, None);
        }
    }
    #[test]
    fn nested_effort_repair_preserves_other_options() {
        let mut r = json!({"reasoning":{"effort":"high","summary":"auto"}});
        let (key, patch) = repair(
            400,
            "reasoning is mandatory. Supported levels: low",
            &r,
            "codex_responses",
        );
        assert_eq!(key, Some("reasoning_level"));
        patch.apply(&mut r);
        assert_eq!(r["reasoning"], json!({"effort":"low","summary":"auto"}));
        let mut r = json!({"reasoning":{"enabled":false}});
        let (key, patch) = repair(400, "reasoning is mandatory", &r, "");
        assert_eq!(key, Some("reasoning_default"));
        patch.apply(&mut r);
        assert!(r.get("reasoning").is_none());
    }
    #[test]
    fn bounded_grammar_and_image_repairs() {
        let mut r = image_request();
        r["tools"] = json!([{"parameters":{"type":"string","pattern":"x"}}]);
        let mut repairs = Repairs::default();
        let mut state = RetryState::default();
        for msg in [
            "image content is not supported",
            "json-schema-to-grammar error",
        ] {
            let f = ProviderFailure::classify(
                &json!({"status_code":400,"message":msg}),
                &r,
                &Value::Null,
                0.,
            );
            assert!(repairs.correct(&f.repair, &mut state).is_some());
            assert_eq!(repairs.correct(&f.repair, &mut state), None);
        }
        repairs.accepted();
        repairs.patch.apply(&mut r);
        assert!(r["tools"][0]["parameters"].get("pattern").is_none());
        assert_eq!(r["messages"][0]["content"].as_array().unwrap().len(), 1);
    }
}

#[cfg(test)]
mod provider_patch_tests {
    use super::*;
    use crate::agent::turn_api_error::ProviderFailure;
    fn evidence(code: u16, msg: &str, request: &Value, options: &Value) -> RequestEvidence {
        ProviderFailure::classify(
            &json!({"status_code":code,"error":{"message":msg}}),
            request,
            options,
            0.,
        )
        .repair
    }
    #[test]
    fn output_cap_respects_original_param() {
        for key in ["max_tokens", "max_output_tokens", "max_completion_tokens"] {
            for (code, msg, reason) in [
                (400, "max_tokens is limited to 1024", "output_limit"),
                (402, "you can only afford 1,024 tokens", "credit_limit"),
            ] {
                let request = json!({key:4096,"messages":[{"role":"user","content":"hello"}],"temperature":0.25});
                let e = evidence(code, msg, &request, &Value::Null);
                let mut repairs = Repairs::default();
                assert_eq!(
                    repairs.correct(&e, &mut RetryState::default()),
                    Some(reason),
                    "{e:?}"
                );
                let mut result = request.clone();
                repairs.patch.apply(&mut result);
                assert_eq!(result[key], 960);
                assert_eq!(request[key], 4096);
                result[key] = json!(512);
                repairs.patch.apply(&mut result);
                assert_eq!(result[key], 512);
                result[key] = json!(4096);
                repairs.accepted();
                repairs.patch.apply(&mut result);
                assert_eq!(result, request);
            }
        }
    }
    #[test]
    fn never_introduce_or_raise_caps() {
        for raw in [
            Value::Null,
            json!(0),
            json!(-1),
            json!(960),
            json!(512),
            json!("4096"),
            json!(true),
        ] {
            let req = json!({"max_tokens":raw});
            assert_eq!(
                evidence(400, "max_tokens is limited to 1024", &req, &Value::Null).output_cap,
                None
            );
            assert_eq!(
                evidence(402, "can only afford 1024", &req, &Value::Null).affordable,
                None
            );
        }
    }
    #[test]
    fn rejected_output_cannot_trigger_compaction() {
        let req = json!({"max_tokens":2048});
        let e = evidence(
            400,
            "max_tokens is limited to 4096. maximum context length is 8192 tokens",
            &req,
            &Value::Null,
        );
        assert!(e.output_error);
        assert!(e.output_cap.is_none() && e.window.is_none());
        let e = evidence(
            400,
            "maximum context length is 8192 tokens",
            &req,
            &Value::Null,
        );
        assert!(!e.output_error);
        assert_eq!(e.window, Some(8192));
    }
    #[test]
    fn context_reserve_can_be_stricter_than_provider() {
        let req = json!({"max_tokens":8192,"messages":[{"role":"user","content":"hi"}]});
        let e = evidence(
            400,
            "max_tokens is limited to 4096",
            &req,
            &json!({"context_length":1024}),
        );
        assert!(e.output_cap.is_some_and(|v| v > 0 && v <= 960));
    }
    #[test]
    fn reductions_have_independent_budgets() {
        let mut repairs = Repairs::default();
        let mut state = RetryState::default();
        let mut request = json!({"max_tokens":16384});
        for (i, n) in [8192, 4096, 2048, 1024].iter().enumerate() {
            let e = evidence(
                400,
                &format!("max_tokens is limited to {n}"),
                &request,
                &Value::Null,
            );
            assert_eq!(repairs.correct(&e, &mut state).is_some(), i < 3);
            repairs.patch.apply(&mut request);
        }
        let credit = evidence(402, "can only afford 800", &request, &Value::Null);
        assert_eq!(repairs.correct(&credit, &mut state), Some("credit_limit"));
        assert_eq!(repairs.correct(&credit, &mut state), None);
        repairs.accepted();
        assert_eq!(repairs.correct(&credit, &mut state), Some("credit_limit"));
    }
    #[test]
    fn unrelated_status_cannot_change_output() {
        for code in [401, 403, 404, 429] {
            let req = json!({"max_tokens":4096});
            for msg in ["max_tokens is limited to 1024", "you can only afford 1024"] {
                let e = evidence(code, msg, &req, &Value::Null);
                assert_eq!(
                    Repairs::default().correct(&e, &mut RetryState::default()),
                    None
                );
            }
        }
    }
    #[test]
    fn known_levels_only_then_omit() {
        let mut repairs = Repairs::default();
        let mut state = RetryState::default();
        let options = json!({"profile":{"supported_reasoning_efforts":["low","medium"]}});
        let msg = "reasoning is mandatory. Supported levels: low, high, injected";
        let mut r = json!({"reasoning_effort":"medium","thinking":{"enabled":true}});
        let e = evidence(400, msg, &r, &options);
        assert_eq!(e.allowed_effort.as_deref(), Some("low"));
        assert_eq!(repairs.correct(&e, &mut state), Some("reasoning_level"));
        repairs.patch.apply(&mut r);
        assert_eq!(r["reasoning_effort"], "low");
        let e = evidence(400, msg, &r, &options);
        assert_eq!(repairs.correct(&e, &mut state), Some("reasoning_default"));
        repairs.patch.apply(&mut r);
        assert_eq!(r, json!({"thinking":{"enabled":true}}));
        assert_eq!(repairs.correct(&e, &mut state), None);
    }
    #[test]
    fn omitted_or_unrecognized_reasoning_is_not_enabled() {
        for sent in [
            json!("none"),
            json!("unexpected"),
            Value::Null,
            json!(1),
            json!(""),
            json!("z".repeat(100)),
        ] {
            let mut r = json!({"reasoning_effort":sent});
            let e = evidence(
                400,
                "reasoning is mandatory. Supported levels: high",
                &r,
                &Value::Null,
            );
            let mut repairs = Repairs::default();
            let decision = repairs.correct(&e, &mut RetryState::default());
            assert_ne!(decision, Some("reasoning_level"));
            repairs.patch.apply(&mut r);
            assert_ne!(r["reasoning_effort"], "high");
        }
    }
    #[test]
    fn codex_replay_is_scoped_and_idempotent() {
        let mut req = json!({"messages":[{"role":"assistant","content":"a","codex_reasoning_items":[{"encrypted_content":"x"}]},{"role":"user","codex_reasoning_items":[1]}]});
        let msg = "invalid_encrypted_content";
        assert!(!evidence(400, msg, &req, &Value::Null).stale_codex);
        let options = json!({"api_mode":"codex_responses"});
        let e = evidence(400, msg, &req, &options);
        let mut repairs = Repairs::default();
        let mut state = RetryState::default();
        assert_eq!(repairs.correct(&e, &mut state), Some("codex_replay"));
        assert_eq!(repairs.correct(&e, &mut state), None);
        repairs.patch.apply(&mut req);
        assert_eq!(
            req["messages"][0],
            json!({"role":"assistant","content":"a"})
        );
        assert_eq!(req["messages"][1]["codex_reasoning_items"], json!([1]));
        assert!(!evidence(400, msg, &req, &options).stale_codex);
    }
    #[test]
    fn only_signed_assistant_parts_are_removed() {
        for key in ["content", "anthropic_content_blocks", "provider_data"] {
            let blocks = json!([{"type":"thinking","signature":"x"},{"type":"text","text":"visible"},{"type":"redacted_thinking"},{"type":"tool_use","id":"1"}]);
            let mut msg = json!({"role":"assistant"});
            msg[key] = if key == "provider_data" {
                json!({"anthropic_content_blocks":blocks})
            } else {
                blocks.clone()
            };
            let mut user = msg.clone();
            user["role"] = json!("user");
            let mut r = json!({"messages":[msg,user]});
            let options = json!({"api_mode":"anthropic_messages"});
            let reason = "thinking signature cannot be modified";
            assert!(!evidence(400, reason, &r, &Value::Null).stale_thinking);
            let e = evidence(400, reason, &r, &options);
            let mut repairs = Repairs::default();
            let mut state = RetryState::default();
            assert_eq!(repairs.correct(&e, &mut state), Some("thinking_signature"));
            repairs.patch.apply(&mut r);
            let kept = &r["messages"][0][key];
            let kept = if key == "provider_data" {
                &kept["anthropic_content_blocks"]
            } else {
                kept
            };
            assert_eq!(*kept, json!([blocks[1], blocks[3]]));
            assert_eq!(r["messages"][1], user);
            assert_eq!(repairs.correct(&e, &mut state), None);
            assert!(!evidence(400, reason, &r, &options).stale_thinking);
        }
    }
}
