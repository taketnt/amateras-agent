//! API failure decisions. Recovery and dispatch are explicitly driven by the caller.
use super::{
    error_classifier::{classify_api_error, ClassifiedError},
    turn_retry_state::{RouteAttemptTally, TurnRetryState},
};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiErrorAction {
    Stop,
    Retry,
    Compress,
    RebuildPrimary,
    Fallback,
    Interrupted,
}

pub struct ApiErrorVerdict {
    pub action: ApiErrorAction,
    pub classified: ClassifiedError,
    pub attempts: u64,
}

#[derive(Default, Debug)]
pub struct RetryBudget {
    pub retries: u64,
    pub max_retries: u64,
    pub compression_attempts: u64,
    pub max_compression_attempts: u64,
    pub route_visit: u64,
    pub attempts: RouteAttemptTally,
    pub state: TurnRetryState,
}

pub fn is_local_validation_error(error: &Value) -> bool {
    let kind = error["type"].as_str().unwrap_or_default();
    let text = error["message"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(kind, "ValueError" | "TypeError")
        && error["provider_stream_parse_error"] != true
        && !(kind == "TypeError" && text.contains("nonetype") && text.contains("not iterable"))
}

pub fn rebuild_primary_before_fallback(error: &Value, pending_fallback: bool) -> bool {
    let mut cursor = Some(error);
    while let Some(current) = cursor {
        if matches!(
            current["type"].as_str(),
            Some("ConnectError" | "ConnectTimeout")
        ) {
            return !pending_fallback;
        }
        cursor = current
            .get("cause")
            .filter(|v| !v.is_null())
            .or_else(|| current.get("context"));
    }
    true
}

pub fn rebuild_primary_once(budget: &mut RetryBudget, recover: impl FnOnce() -> bool) -> bool {
    if budget.state.primary_recovery_attempted || !recover() {
        return false;
    }
    budget.state.primary_recovery_attempted = true;
    budget.state.has_retried_429 = false;
    budget.retries = 0;
    true
}

pub fn settle_unrecovered_error(
    error: &Value,
    classification: &ClassifiedError,
    budget: &mut RetryBudget,
    options: &Value,
) -> ApiErrorAction {
    use ApiErrorAction::*;
    if options["interrupted"] == true {
        return Interrupted;
    }
    if is_local_validation_error(error)
        || error["persistent_rejected"] == true
        || options["delivered_partial"] == true
    {
        return Stop;
    }
    if classification.should_compress
        && budget.compression_attempts < budget.max_compression_attempts
    {
        budget.compression_attempts += 1;
        return Compress;
    }
    let fallback = options["pending_fallback"] == true && classification.should_fallback;
    budget.retries = budget.retries.saturating_add(1);
    if classification.retryable && budget.retries < budget.max_retries {
        if classification.status_code == Some(429) {
            budget.state.has_retried_429 = true;
        }
        return Retry;
    }
    if classification.retryable
        && options["can_rebuild_primary"] == true
        && !budget.state.primary_recovery_attempted
        && rebuild_primary_before_fallback(error, fallback)
    {
        return RebuildPrimary;
    }
    if fallback {
        return Fallback;
    }
    Stop
}

pub fn handle_api_error(
    error: &Value,
    options: &Value,
    budget: &mut RetryBudget,
    now: f64,
) -> ApiErrorVerdict {
    let classified = classify_api_error(
        error,
        options["provider"].as_str().unwrap_or_default(),
        options["model"].as_str().unwrap_or_default(),
        now,
    );
    let attempts = budget.attempts.record(budget.route_visit);
    let action = settle_unrecovered_error(error, &classified, budget, options);
    ApiErrorVerdict {
        action,
        classified,
        attempts,
    }
}
