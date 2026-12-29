//! Decide whether an auxiliary request is eligible for a short delay. No sleeping or retry I/O.
use super::auxiliary_error_policy::{same_key_retry, Failure};
use serde_json::Value;

pub const RATE_LIMIT_RETRIES: u32 = 1;
pub const RATE_LIMIT_BACKOFF_BASE: f64 = 1.0;
pub const RATE_LIMIT_BACKOFF_CAP: f64 = 4.0;
pub const RATE_LIMIT_RETRY_AFTER_CAP: f64 = 5.0;

fn seconds(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite() && *n > 0.0)
}

pub fn rate_limit_retry_after(error: &Value) -> Option<f64> {
    for field in [
        &error["retry_after"],
        &error["body"]["retry_after"],
        &error["body"]["error"]["retry_after"],
    ] {
        if let Some(n) = seconds(field) {
            return Some(n);
        }
    }
    for headers in [
        &error["headers"],
        &error["response"]["headers"],
        &error["response"]["ResponseMetadata"]["HTTPHeaders"],
    ] {
        if let Some(fields) = headers.as_object() {
            for (k, v) in fields {
                if k.eq_ignore_ascii_case("retry-after") {
                    if let Some(n) = seconds(v) {
                        return Some(n);
                    }
                }
                if k.eq_ignore_ascii_case("retry-after-ms") {
                    if let Some(n) = seconds(v) {
                        return Some(n / 1000.0);
                    }
                }
            }
        }
    }
    None
}

pub fn rate_limit_wait(error: &Value, attempt: u32, jitter: f64) -> Option<f64> {
    if let Some(seconds) = rate_limit_retry_after(error) {
        return (seconds <= RATE_LIMIT_RETRY_AFTER_CAP).then_some(seconds);
    }
    let delay = (RATE_LIMIT_BACKOFF_BASE * 2f64.powi(attempt.saturating_sub(1).min(63) as i32))
        .min(RATE_LIMIT_BACKOFF_CAP);
    Some(delay * (1.0 + 0.5 * jitter.clamp(0.0, 1.0)))
}

pub fn rate_limit_retry_rungs(f: &Failure<'_>, already_attempted: u32, jitter: f64) -> Option<f64> {
    if already_attempted >= RATE_LIMIT_RETRIES || !same_key_retry(f.verdict) {
        return None;
    }
    rate_limit_wait(f.error, already_attempted + 1, jitter)
}
