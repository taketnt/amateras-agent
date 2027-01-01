//! Bounded retries for transient failures of recurring jobs.
use super::{
    constants::is_recurring,
    extra_fire::is_extra,
    jobs_normalize::truthy,
    jobs_time::{parse_aware, utc_iso},
    occurrences::scheduled_instant,
};
use serde_json::{json, Value};
pub const RETRY_DELAYS_SECONDS: &[i64] = &[300, 900, 1800];
pub const MODEL_UNREACHABLE_CAUSE: &str = "model_unreachable";
pub const STORAGE_BUSY_CAUSE: &str = "storage_busy";
pub const STORAGE_BUSY_RETRY_DELAYS_SECONDS: &[i64] = &[60, 300];
pub const STATE_KEY: &str = "unreachable_retry";
pub fn retry_enabled(config: &Value) -> bool {
    config["cron"]["retry_unreachable"] != false
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnFailure {
    pub error: String,
    pub failure_reason: Option<String>,
    pub transient_provider_error: bool,
}
pub fn failed_turn_error(result: &Value, final_response_text: &str) -> TurnFailure {
    let error = result["error"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(final_response_text);
    TurnFailure {
        error: if error.is_empty() {
            "agent reported failure"
        } else {
            error
        }
        .into(),
        failure_reason: result["failure_reason"].as_str().map(String::from),
        transient_provider_error: false,
    }
}
pub fn is_model_unreachable_failure(failure: &TurnFailure, session_api_calls: u64) -> bool {
    session_api_calls == 0
        && (matches!(
            failure.failure_reason.as_deref(),
            Some("server_error" | "overloaded" | "timeout")
        ) || failure.transient_provider_error)
}
pub fn is_session_storage_busy_failure(result: &Value) -> bool {
    result["failed"] == true
        && result["failure_reason"] == "session_persistence_failed:locked"
        && !truthy(&result["tool_calls_attempted"])
}
pub fn flag_transient_retry_failure(
    job: &mut Value,
    failure: &TurnFailure,
    session_api_calls: u64,
    result: &Value,
) -> Option<&'static str> {
    if !job.is_object()
        || [
            "script",
            "monitor_script",
            "monitor_url",
            "manual_run_prompt",
        ]
        .iter()
        .any(|k| truthy(&job[*k]))
        || is_extra(job)
    {
        return None;
    }
    if is_model_unreachable_failure(failure, session_api_calls) {
        job["_model_unreachable"] = json!(true);
        Some(MODEL_UNREACHABLE_CAUSE)
    } else if is_session_storage_busy_failure(result) {
        job["_session_storage_busy"] = json!(true);
        Some(STORAGE_BUSY_CAUSE)
    } else {
        None
    }
}
fn normalize(cause: &str) -> &'static str {
    if cause == STORAGE_BUSY_CAUSE {
        STORAGE_BUSY_CAUSE
    } else {
        MODEL_UNREACHABLE_CAUSE
    }
}
fn retry_cause(job: &Value) -> &'static str {
    if truthy(&job["_session_storage_busy"]) {
        STORAGE_BUSY_CAUSE
    } else if truthy(&job["_model_unreachable"]) {
        MODEL_UNREACHABLE_CAUSE
    } else {
        normalize(job[STATE_KEY]["cause"].as_str().unwrap_or_default())
    }
}
fn ladder_instant(
    job: &Value,
    natural: Option<f64>,
    now: f64,
    cause: &str,
    enabled: bool,
) -> Option<(usize, f64)> {
    if !enabled || !is_recurring(job) || job["state"] == "paused" || !now.is_finite() {
        return None;
    }
    let attempt = match &job[STATE_KEY]["attempt"] {
        Value::Null => 0,
        n => usize::try_from(n.as_u64()?).ok()?,
    };
    let delays = if cause == STORAGE_BUSY_CAUSE {
        STORAGE_BUSY_RETRY_DELAYS_SECONDS
    } else {
        RETRY_DELAYS_SECONDS
    };
    let at = now + *delays.get(attempt)? as f64;
    if natural.is_some_and(|next| next <= at || !next.is_finite()) {
        return None;
    }
    Some((attempt + 1, at))
}
pub fn is_retry_run(job: &Value) -> bool {
    job["_scheduled_instant"].as_str().is_some_and(|s| {
        job[STATE_KEY]["at"]
            .as_str()
            .and_then(scheduled_instant)
            .as_deref()
            == Some(s)
    })
}
pub fn is_retry_fire(job: &Value, next_run: &str) -> bool {
    job[STATE_KEY]["at"] == next_run && job[STATE_KEY]["expr"] == job["schedule"]["expr"]
}
pub fn clear_state(job: &mut Value) {
    if let Some(m) = job.as_object_mut() {
        m.remove(STATE_KEY);
    }
}
/// natural_next is computed by the scheduler, including the job time zone.
pub fn will_retry(job: &Value, natural_next: Option<f64>, now: f64, enabled: bool) -> bool {
    let repeat = &job["repeat"];
    let n = repeat["completed"]
        .as_i64()
        .unwrap_or_default()
        .saturating_add(i64::from(!is_retry_run(job)));
    if repeat["times"]
        .as_i64()
        .is_some_and(|limit| limit > 0 && n >= limit)
    {
        return false;
    }
    natural_next.is_some()
        && ladder_instant(job, natural_next, now, retry_cause(job), enabled).is_some()
}
pub fn plan_retry(job: &mut Value, cause: &str, now: f64, enabled: bool) -> bool {
    let cause = normalize(cause);
    let natural = job["next_run_at"].as_str().and_then(parse_aware);
    let Some((attempt, at)) = ladder_instant(job, natural, now, cause, enabled) else {
        clear_state(job);
        return false;
    };
    let stamp = utc_iso(at);
    job[STATE_KEY] =
        json!({"attempt":attempt,"at":stamp,"expr":job["schedule"]["expr"],"cause":cause});
    job["next_run_at"] = json!(stamp);
    job["state"] = json!("scheduled");
    true
}
crate::hermes_cli::config::readers! {
    CronCfg {
        retry_unreachable,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        manual_run_prompt,
        model_unreachable ["_model_unreachable"],
        monitor_script,
        monitor_url,
        next_run_at,
        repeat || {},
        schedule || {},
        scheduled_instant ["_scheduled_instant"],
        script,
        session_storage_busy ["_session_storage_busy"],
        state,
        timezone,
    }
    Result {
        error,
        failed,
        failure_reason,
        tool_calls_attempted,
    }
    State {
        at,
        expr,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        script_or_monitor_script_or_monitor_url ["script", "monitor_script", "monitor_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    CronCfg {
        retry_unreachable,
    }
    Repeat {
        completed || 0,
        times,
    }
}

crate::native::inputs::assign! {
    Job {
        set_model_unreachable ["_model_unreachable"] => true,
        set_next_run_at ["next_run_at"],
        set_session_storage_busy ["_session_storage_busy"] => true,
        set_state ["state"] => "scheduled",
    }
}

crate::native::inputs::checks! {
    CronCfg {
        retry_unreachable_is_not_false ["retry_unreachable"] ne => false,
    }
    Job {
        has_manual_run_prompt ["manual_run_prompt"] truthy,
        has_model_unreachable ["_model_unreachable"] truthy,
        has_session_storage_busy ["_session_storage_busy"] truthy,
        state_is_not_paused ["state"] ne => "paused",
    }
    Result {
        failed_is_true ["failed"] eq => true,
        has_tool_calls_attempted ["tool_calls_attempted"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_windows_and_repeat_limit() {
        let mut j =
            json!({"schedule":{"kind":"interval","expr":"x"},"repeat":{"times":2,"completed":1}});
        assert!(!will_retry(&j, Some(1800.), 0., true));
        assert!(plan_retry(&mut j, STORAGE_BUSY_CAUSE, 0., true));
        assert!(is_retry_fire(&j, &utc_iso(60.)));
        j["_scheduled_instant"] = json!(scheduled_instant(&utc_iso(60.)));
        assert!(will_retry(&j, Some(1800.), 60., true));
        j["next_run_at"] = json!(utc_iso(360.));
        assert!(!plan_retry(&mut j, STORAGE_BUSY_CAUSE, 60., true));
        assert!(j.get(STATE_KEY).is_none());
    }
    #[test]
    fn avoid_replaying_side_effects() {
        let mut j = json!({});
        let mut result = json!({"failed":true,"failure_reason":"session_persistence_failed:locked","tool_calls_attempted":true});
        let f = failed_turn_error(&result, "");
        assert_eq!(flag_transient_retry_failure(&mut j, &f, 0, &result), None);
        result["tool_calls_attempted"] = json!(false);
        assert_eq!(
            flag_transient_retry_failure(&mut j, &f, 1, &result),
            Some(STORAGE_BUSY_CAUSE)
        );
        let err = failed_turn_error(&json!({"failure_reason":"timeout"}), "");
        assert!(!is_model_unreachable_failure(&err, 1));
        assert!(is_model_unreachable_failure(&err, 0));
        j["fire_claim"] = json!({"extra_slot":"x"});
        assert_eq!(flag_transient_retry_failure(&mut j, &err, 0, &result), None);
    }
}
