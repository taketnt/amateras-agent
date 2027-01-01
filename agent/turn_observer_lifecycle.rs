//! Arm on turn start. Explicit completion disarms the fallback hook.
use serde_json::{json, Value};
const FAILURE_CLASSES: &[&str] = &[
    "auth",
    "auth_permanent",
    "billing",
    "rate_limit",
    "upstream_rate_limit",
    "upstream_blocked",
    "region_blocked",
    "overloaded",
    "server_error",
    "timeout",
    "ssl_cert_verification",
    "context_overflow",
    "payload_too_large",
    "image_too_large",
    "image_corrupt",
    "model_not_found",
    "provider_policy_blocked",
    "data_policy_denied",
    "content_policy_blocked",
    "guardrail_blocked",
    "model_entitlement",
    "incomplete_response",
    "format_error",
    "role_alternation",
    "invalid_encrypted_content",
    "multimodal_tool_content_unsupported",
    "reasoning_mandatory",
    "reasoning_configuration",
    "thinking_signature",
    "long_context_tier",
    "oauth_long_context_beta_forbidden",
    "llama_cpp_grammar_pattern",
    "unknown",
];
pub fn turn_failure_fields(result: &Value, interrupted: bool) -> Value {
    let class = result["failure_reason"]
        .as_str()
        .filter(|s| FAILURE_CLASSES.contains(s) && !interrupted && result["failed"] == true);
    let attempts = &result["failure_attempts"];
    json!({"failure_class":class,
        "failure_retryable":class.and_then(|_|result["failure_retryable"].as_bool()),
        "failure_resets_at":class.filter(|_|result["failure_resets_at"].is_number()).map(|_|&result["failure_resets_at"]),
        "failure_attempts":class.filter(|_|attempts.is_i64()||attempts.is_u64()).map(|_|attempts)})
}

pub struct Observation<'a> {
    pending: Option<Value>,
    pub result: Value,
    pub interrupted: bool,
    pub failed: bool,
    conversation: &'a dyn Fn() -> Option<String>,
    hook: &'a mut dyn FnMut(Value),
}
impl Observation<'_> {
    pub fn mark_turn_started(&mut self, identity: Value) {
        if identity.is_object() {
            self.pending = Some(identity);
        }
    }
    pub fn mark_turn_finished(&mut self, turn_id: &Value) {
        if self
            .pending
            .as_ref()
            .is_some_and(|v| v.get("turn_id") == Some(turn_id))
        {
            self.pending = None;
        }
    }
}
impl Drop for Observation<'_> {
    fn drop(&mut self) {
        let Some(mut event) = self.pending.take() else {
            return;
        };
        let error = self.failed || std::thread::panicking();
        let result = &self.result;
        let interrupted = self.interrupted || result["interrupted"] == true;
        let completed = result["completed"] == true && !error && !interrupted;
        let failed = !interrupted
            && (error
                || result["failed"] == true
                || (!completed
                    && !result["error"].is_null()
                    && result["error"] != false
                    && result["error"] != ""));
        let reason = ["turn_exit_reason", "failure_reason"]
            .iter()
            .filter_map(|&k| result[k].as_str())
            .find(|s| !s.is_empty())
            .unwrap_or(if interrupted {
                "interrupted"
            } else if error {
                "exception"
            } else {
                "early_return"
            });
        event["completed"] = completed.into();
        event["interrupted"] = interrupted.into();
        event["failed"] = failed.into();
        event["turn_exit_reason"] = reason.into();
        let id = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.conversation)()))
            .ok()
            .flatten()
            .filter(|s| !s.is_empty());
        event["conversation_id"] = json!(id);
        if let Value::Object(fields) = turn_failure_fields(result, interrupted) {
            event.as_object_mut().unwrap().extend(fields);
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.hook)(event)));
    }
}
pub fn observe_turn_completion<T, E>(
    conversation: impl Fn() -> Option<String>,
    mut hook: impl FnMut(Value),
    run: impl FnOnce(&mut Observation<'_>) -> Result<T, E>,
) -> Result<T, E> {
    let mut obs = Observation {
        pending: None,
        result: Value::Null,
        interrupted: false,
        failed: false,
        conversation: &conversation,
        hook: &mut hook,
    };
    let result = run(&mut obs);
    obs.failed |= result.is_err();
    result
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        completed => false,
        error,
        failed,
        failure_reason,
        interrupted,
        turn_exit_reason,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        turn_exit_reason_or_failure_reason ["turn_exit_reason", "failure_reason"],
    }
}
