//! Failure metadata and display-only notices. Error details supplied here must be redacted.
use serde_json::{json, Value};
pub const FAILED_TURN_NOTICE: &str =
    "Your request was not processed. Send it again if you still want me to carry it out.";
pub const AUTOMATION_INTERRUPTED_NOTICE:&str="An automated delivery was interrupted and was not run again. Some actions may already have run; verify their effects.";
pub const LOST_CHAT_TURN_NOTICE:&str="An earlier request in this chat was interrupted before Amateras finished it. It will not be run again. It may have partly run: check what it did before you send it again. The conversation is not paused, so your next message runs normally.";
pub const _STORED_LOST_CHAT_TURN_NOTICE:&str="Amateras restarted before it finished your last message, so that request was stopped and will not be run again. It may have partly run: check what it did before you send it again. The conversation is not paused, so your next message runs normally.";
pub const PARTIAL_FAILED_TURN_NOTICE:&str="This turn did not complete. Some actions may already have run; verify their effects before resending.";
pub const FAILED_TURN_DISPLAY_KIND: &str = "failed_turn";

pub fn stamp_failure(result: &mut Value, reason: &str, retryable: bool) {
    if !result.is_object() {
        return;
    }
    result["failure_reason"] = json!(reason);
    result["failure_retryable"] = json!(retryable);
}

pub fn untyped_failed_turn_display_kind(role: &str, content: &str) -> Option<&'static str> {
    (role == "assistant"
        && [
            FAILED_TURN_NOTICE,
            PARTIAL_FAILED_TURN_NOTICE,
            AUTOMATION_INTERRUPTED_NOTICE,
            LOST_CHAT_TURN_NOTICE,
            _STORED_LOST_CHAT_TURN_NOTICE,
        ]
        .contains(&content.trim()))
    .then_some(FAILED_TURN_DISPLAY_KIND)
}
pub fn failed_turn_notice(messages: &[Value]) -> &'static str {
    if messages.iter().any(|m| {
        m["role"] == "tool"
            || m["role"] == "assistant" && m["tool_calls"].as_array().is_some_and(|c| !c.is_empty())
    }) {
        PARTIAL_FAILED_TURN_NOTICE
    } else {
        FAILED_TURN_NOTICE
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitFailure {
    pub reason: &'static str,
    pub retryable: bool,
    pub fails_turn: bool,
}
const EXITS: &[(&str, &str, bool, bool)] = &[
    ("empty_response_exhausted", "empty_response", true, false),
    (
        "all_retries_exhausted_no_response",
        "server_error",
        true,
        true,
    ),
    ("pending_tool_result", "loop_error", true, true),
    ("interpreter_shutdown", "interpreter_shutdown", false, true),
    ("local_processing_error", "loop_error", false, false),
    ("repeated_outer_errors", "loop_error", true, true),
    ("error_near_max_iterations", "loop_error", true, true),
    (
        "context_compression_timeout",
        "context_overflow",
        false,
        true,
    ),
    (
        "context_compression_exhausted",
        "context_overflow",
        false,
        true,
    ),
    (
        "ollama_runtime_context_too_small",
        "context_overflow",
        false,
        true,
    ),
    ("redirect_restart_limit_exceeded", "loop_error", true, false),
    ("rebuilt_restart_limit_exceeded", "loop_error", true, false),
];

pub fn exit_reason_failure(reason: &str) -> Option<ExitFailure> {
    EXITS
        .iter()
        .find_map(|&(prefix, code, retryable, fails_turn)| {
            reason.starts_with(prefix).then_some(ExitFailure {
                reason: code,
                retryable,
                fails_turn,
            })
        })
}
pub fn invalid_response_failure_reason(response: &Value) -> &'static str {
    let code = &response["error"]["code"];
    match code.as_i64().or_else(|| code.as_str()?.trim().parse().ok()) {
        Some(429) => "rate_limit",
        Some(500 | 502) => "server_error",
        Some(503 | 529) => "overloaded",
        Some(504 | 524) => "timeout",
        _ => "invalid_response",
    }
}
pub fn is_max_iteration_handoff(result: &Value) -> bool {
    result["failed"] != true
        && result["interrupted"] != true
        && result["completed"] == false
        && result["turn_exit_reason"]
            .as_str()
            .is_some_and(|s| s.starts_with("max_iterations_reached("))
        && result["final_response"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
}
pub fn is_free_model(model: &str) -> bool {
    model.trim().ends_with(":free")
}

pub fn failure_cause_gloss(reason: &str, subject: &str, possessive: &str) -> Option<String> {
    let text=match reason {
        "timeout"=>"the AI model service did not respond in time",
        "rate_limit"|"upstream_rate_limit"=>"the AI model service was rate-limited (too many requests)",
        "overloaded"=>"the AI model service is overloaded right now",
        "server_error"=>"the AI model service returned an internal error",
        "auth"|"auth_permanent"=>"the AI model service rejected the sign-in",
        "upstream_blocked"=>"a firewall/CDN in front of the AI model service blocked the request",
        "region_blocked"=>"the AI model service does not serve requests from this region",
        "reasoning_configuration"=>"the AI model service does not allow the configured reasoning level for this model",
        "guardrail_blocked"=>"the AI model service's prompt-injection guardrail rejected the request",
        "model_not_found"=>return Some(format!("the model {subject} uses was not found at the AI model service")),
        "content_policy_blocked"=>"the AI model service's safety filter rejected the request",
        "provider_policy_blocked"=>"the AI model service refused the request because of a policy on the account",
        "data_policy_denied"=>return Some(format!("{possessive} context holds a connected-app result that needs a model that does not train on data")),
        "context_overflow"|"payload_too_large"=>return Some(format!("{possessive} request grew too large for the model")),
        _=>return None,
    };
    Some(text.into())
}

fn field(fields: &Value, key: &str) -> String {
    match &fields[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub fn site_copy(code: &str, fields: &Value) -> Option<String> {
    let model = field(fields, "model");
    let label = field(fields, "label");
    let detail = field(fields, "detail");
    Some(match code {
        "context_overflow"=>format!("The conversation exceeds the context window for {model}. Try /compress or start a new session with /new."),
        "payload_too_large"=>format!("This conversation and its attachments are too large for {model}. Try /compress or /new."),
        "compression_disabled"=>format!("The conversation is too long for {model}. Automatic compression is disabled. Run /compress or /new."),
        "server_context_rejection"=>format!("The server rejected {} tokens for {model} despite a window of {}. Check the server settings and try /retry.",field(fields,"tokens"),field(fields,"window")),
        "malformed_tool_call"=>format!("{model} sent invalid tool arguments. These calls did not run. Check earlier actions before retrying."),
        "truncated"|"truncated_unreported"=>"The model's reply was cut off. The incomplete action did not run. Ask for the work in smaller steps.".into(),
        "invalid_response"=>format!("{label} returned an invalid response {} times. Try /retry or /model.\n\nDetails: {detail}",field(fields,"attempts")),
        "loop_error"|"local_processing_error"=>format!("Amateras stopped this turn after a processing error.\n\nDetails: {detail}"),
        "interpreter_shutdown"=>format!("Amateras was shutting down. Reopen your conversation{} and check prior actions before resending.",field(fields,"resume")),
        "stream_dropped_tool_call"|"stream_closed_tool_call"=>format!("The stream from {label} ended before the model finished its action. The incomplete action did not run."),
        "max_iterations_no_summary"=>format!("The turn reached its limit of {} tool calls before a summary was available.",field(fields,"limit")),
        _=>return None,
    })
}

pub fn short_detail(text: &str, limit: usize) -> String {
    let first = text.trim().lines().next().unwrap_or("Error");
    if limit == 0 {
        return String::new();
    }
    if first.chars().count() <= limit {
        return first.into();
    }
    format!("{}…", first.chars().take(limit - 1).collect::<String>())
}

pub fn limit_reset_copy(resets_at: f64, now: f64, local_hh_mm: &str) -> String {
    let seconds = (resets_at - now) as u64;
    if seconds == 0 {
        return String::new();
    }
    let mins = seconds.div_ceil(60);
    let wait = if mins >= 60 {
        format!("{}h {:02}m", mins / 60, mins % 60)
    } else {
        format!("{mins}m")
    };
    format!("Limit resets at {local_hh_mm} (in {wait}).")
}

pub fn exhausted_copy(
    reason: &str,
    label: &str,
    attempts: u32,
    summary: &str,
    reset_seconds: Option<f64>,
) -> String {
    let limited = matches!(reason, "rate_limit" | "upstream_rate_limit");
    let lead = match reason {
        _ if limited && attempts == 1 => format!("{label} is rate-limiting requests right now"),
        _ if limited => format!("{label} rate-limited every one of {attempts} attempts"),
        "overloaded" => format!("{label} reported it was overloaded on all {attempts} attempts"),
        "server_error" => format!("{label} returned a server error on all {attempts} attempts"),
        "timeout" => format!("{label} didn't respond in time on any of {attempts} attempts"),
        _ => format!("{label} didn't answer after {attempts} attempts"),
    };
    let remedy = if let Some(t) = reset_seconds
        .filter(|n| n.is_finite() && (*n >= 120.0 || limited && attempts == 1 && *n > 0.0))
    {
        format!(
            "Wait {:.0} seconds before using /retry, or switch models with /model.",
            t.ceil()
        )
    } else {
        "Wait a minute and send /retry, or switch models with /model.".into()
    };
    format!("{lead}. {remedy}\n\nProvider said: {summary}")
}

pub fn content_policy_copy(label: &str, summary: &str) -> String {
    format!("{label}'s safety filter refused this request. You can continue with another question.\n\nProvider said: {summary}")
}

pub fn nonretryable_copy(reason: &str, label: &str, model: &str, summary: &str) -> String {
    if reason == "content_policy_blocked" {
        return content_policy_copy(label, summary);
    }
    let body=match reason {
        "model_not_found"=>format!("Model '{model}' is unavailable on {label}. Select a model with /model."),
        "auth"|"auth_permanent"=>format!("{label} could not authenticate this account. Check your provider settings."),
        "data_policy_denied"=>format!("This conversation requires a model that does not train on your data. {model} cannot accept it."),
        "reasoning_configuration"=>format!("{label} rejected the configured reasoning effort for {model}."),
        "ssl_cert_verification"=>format!("Amateras could not verify the certificate for {label}."),
        "format_error"=>format!("{label} rejected the request format."),
        _=>format!("{label} rejected the request. Check your provider settings."),
    };
    format!("{body}\n\nProvider said: {summary}")
}

pub const ORDERED_QWEN_API_KEY_PROVIDERS: &[&str] =
    &["alibaba-token-plan", "alibaba-coding-plan", "alibaba"];

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        detail,
        field,
    }
    Result {
        completed,
        failed,
        final_response || "",
        interrupted,
        turn_exit_reason,
    }
    Row {
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Err {
        code,
    }
}

crate::native::inputs::assign! {
    Result {
        set_failure_reason ["failure_reason"],
        set_failure_retryable ["failure_retryable"],
    }
}

crate::native::inputs::checks! {
    Result {
        completed_is_not_false ["completed"] ne => false,
        failed_is_true ["failed"] eq => true,
        interrupted_is_true ["interrupted"] eq => true,
    }
    Row {
        role_is_assistant ["role"] eq => "assistant",
        role_is_tool ["role"] eq => "tool",
    }
}

crate::native::inputs::normalized! {
    Result {
        final_response_strip ["final_response"] trim true true => "",
    }
}
