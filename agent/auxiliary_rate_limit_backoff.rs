//! Decide whether an auxiliary request is eligible for a short delay. No sleeping or retry I/O.
use super::auxiliary_error_policy::{same_key_retry, Failure};
use serde_json::Value;

pub const RATE_LIMIT_RETRIES: u32 = 1;
pub const RATE_LIMIT_BACKOFF_BASE: f64 = 1.0;
pub const RATE_LIMIT_BACKOFF_CAP: f64 = 4.0;
pub const RATE_LIMIT_RETRY_AFTER_CAP: f64 = 5.0;

pub fn rate_limit_retry_after(error: &Value) -> Option<f64> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    retry_after_at(error, now)
}

fn retry_after_at(error: &Value, now: f64) -> Option<f64> {
    use super::retry_utils::{parse_retry_after_seconds, provider_retry_after_seconds};
    let response = &error["response"];
    let headers = response.get("headers").unwrap_or(&error["headers"]);
    let body = error.get("body").unwrap_or(error);
    provider_retry_after_seconds(headers, body, now).or_else(|| {
        parse_retry_after_seconds(&response["ResponseMetadata"]["HTTPHeaders"], now)
            .filter(|v| *v > 0.)
    })
}

pub fn rate_limit_wait(error: &Value, attempt: u32, jitter: f64) -> Option<f64> {
    if let Some(seconds) = rate_limit_retry_after(error) {
        return (seconds <= RATE_LIMIT_RETRY_AFTER_CAP).then_some(seconds);
    }
    Some(super::retry_utils::jittered_backoff(
        attempt,
        RATE_LIMIT_BACKOFF_BASE,
        RATE_LIMIT_BACKOFF_CAP,
        0.5,
        jitter,
    ))
}
pub fn rate_limit_retry_rungs(f: &Failure<'_>, already_attempted: u32, jitter: f64) -> Option<f64> {
    if already_attempted >= RATE_LIMIT_RETRIES || !same_key_retry(f.verdict) {
        return None;
    }
    rate_limit_wait(f.error, already_attempted + 1, jitter)
}

#[test]
fn cooldown_precedence_and_caps() {
    assert_eq!(
        retry_after_at(
            &serde_json::json!({"response":{"headers":{"Retry-After":"Thu, 01 Jan 1970 00:00:10 GMT"}}}),
            7.
        ),
        Some(3.)
    );
    use serde_json::json;
    let mut error = json!({"response":{"headers":{"Retry-After":"6"}},"body":{"retry_after":1,"error":{"retry_after":2}}});
    assert_eq!(rate_limit_wait(&error, 1, 0.), None);
    error["response"]["headers"] = json!({"retry-after":"0"});
    assert_eq!(rate_limit_retry_after(&error), Some(2.));
    assert_eq!(
        rate_limit_wait(
            &json!({"response":{"ResponseMetadata":{"HTTPHeaders":{"retry-after":"5"}}}}),
            1,
            0.
        ),
        Some(5.)
    );
    assert_eq!(rate_limit_wait(&Value::Null, 1, 1.), Some(1.5));
    assert_eq!(rate_limit_wait(&Value::Null, 64, 0.), Some(4.));
}

crate::native::inputs::fields! {
    Response {
        response_metadata ["ResponseMetadata"] => {},
    }
}
