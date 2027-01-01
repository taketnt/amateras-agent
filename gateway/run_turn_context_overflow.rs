//! Distinguish oversized inputs from output-budget rejections before compaction.
use serde_json::Value;
const OVERFLOW: [&str; 12] = [
    "context length",
    "context size",
    "context window",
    "maximum context",
    "token limit",
    "too many tokens",
    "reduce the length",
    "exceeds the limit",
    "request entity too large",
    "prompt is too long",
    "payload too large",
    "input is too long",
];
pub fn overflow_verdict(reason: &str, error: &str, history_len: usize) -> bool {
    let reason = reason.trim();
    match reason {
        "context_overflow" | "payload_too_large" | "long_context_tier" => true,
        "" | "format_error" | "unknown" => {
            let err = error.to_ascii_lowercase();
            OVERFLOW.iter().any(|s| err.contains(*s))
                || (reason.is_empty() && err.contains("400") && history_len > 50)
        }
        _ => false,
    }
}
pub fn is_context_overflow_failure_result(result: &Value, history_len: usize) -> bool {
    result["failed"] == true
        && (result["compression_exhausted"] == true
            || overflow_verdict(
                result["failure_reason"].as_str().unwrap_or_default(),
                result["error"].as_str().unwrap_or_default(),
                history_len,
            ))
}
/// Classifier inputs are local. A failed classification permits only the legacy heuristics.
pub trait ErrorClassifier {
    fn estimate_messages_tokens_rough(&self, history: &[Value]) -> u64;
    fn classify_api_error(
        &self,
        error: &str,
        approx_tokens: u64,
        num_messages: usize,
    ) -> Option<String>;
    fn is_output_cap_error(&self, error: &str) -> bool;
    fn available_output_tokens(&self, error: &str) -> Option<u64>;
}
fn escaped_error_reason(
    classifier: &impl ErrorClassifier,
    error: &str,
    history: &[Value],
    last_prompt_tokens: &Value,
) -> String {
    let known = last_prompt_tokens
        .as_u64()
        .filter(|n| *n > 0)
        .unwrap_or_else(|| classifier.estimate_messages_tokens_rough(history));
    classifier
        .classify_api_error(error, known, history.len())
        .unwrap_or_default()
}
pub fn is_context_overflow_exception(
    classifier: &impl ErrorClassifier,
    error: &str,
    history: &[Value],
    last_prompt_tokens: &Value,
) -> bool {
    let text = error.to_ascii_lowercase();
    if (classifier.is_output_cap_error(error)
        || classifier.available_output_tokens(error).is_some())
        && !text.contains("prompt is too long")
        && !text.contains("input is too long")
    {
        return false;
    }
    overflow_verdict(
        &escaped_error_reason(classifier, error, history, last_prompt_tokens),
        &text,
        history.len(),
    )
}
pub fn is_content_policy_exception(
    classifier: &impl ErrorClassifier,
    error: &str,
    history: &[Value],
    last_prompt_tokens: &Value,
) -> bool {
    escaped_error_reason(classifier, error, history, last_prompt_tokens) == "content_policy_blocked"
}

crate::native::inputs::fields! {
    @module result_inputs;
    AgentResult {
        compression_exhausted,
        error || "",
        failed,
        failure_reason || "",
    }
}

crate::native::inputs::checks! {
    AgentResult {
        has_compression_exhausted ["compression_exhausted"] truthy,
        has_failed ["failed"] truthy,
    }
}

crate::native::inputs::normalized! {
    AgentResult {
        error_lower ["error"] lower true true => "",
        failure_reason_strip ["failure_reason"] trim true true => "",
    }
}
