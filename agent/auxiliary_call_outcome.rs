//! Classify auxiliary provider failures, including errors returned in successful HTTP responses.
use super::error_classifier::classify_api_error;
use serde_json::{json, Value};

pub const PROVIDER_ERROR_ATTR: &str = "provider_error";

pub fn embedded_provider_error(response: &Value) -> Option<&Value> {
    response
        .get("error")
        .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
}

pub fn is_cancellation(error: &Value) -> bool {
    error["cancelled"] == true
        || error["interrupted"] == true
        || matches!(
            error["type"].as_str(),
            Some(
                "InterruptedError"
                    | "CancelledError"
                    | "KeyboardInterrupt"
                    | "SystemExit"
                    | "GeneratorExit"
            )
        )
}

pub fn error_class(error: &Value, provider: &str, model: &str, now: f64) -> &'static str {
    if is_cancellation(error) {
        return "unknown";
    }
    let embedded = &error[PROVIDER_ERROR_ATTR];
    let envelope;
    let target = if embedded.is_object() {
        envelope = json!({"message":embedded["message"],"body":{"error":embedded}});
        &envelope
    } else {
        error
    };
    classify_api_error(target, provider, model, now)
        .reason
        .as_str()
}

crate::native::inputs::fields! {
    Response {
        error,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        message || "",
    }
}
