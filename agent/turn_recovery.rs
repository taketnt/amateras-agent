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
