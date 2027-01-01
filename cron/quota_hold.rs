use super::{
    constants::is_recurring,
    extra_fire,
    jobs_time::{parse_aware, utc_iso},
};
use serde_json::Value;
pub const STATE_KEY: &str = "quota_hold_until";
pub const SCHEDULE_EXPR_KEY: &str = "quota_hold_cron_expr";
pub const HOLD_SLACK_SECONDS: f64 = 60.;
pub fn clear_state(job: &mut Value) {
    if let Some(o) = job.as_object_mut() {
        o.remove(STATE_KEY);
        o.remove(SCHEDULE_EXPR_KEY);
    }
}
pub fn hold_active(job: &Value, now: f64) -> bool {
    job[STATE_KEY]
        .as_str()
        .and_then(parse_aware)
        .is_some_and(|t| t > now)
}
pub fn is_recovery_fire(job: &Value, next_run: &str) -> bool {
    job["schedule"]["kind"] == "cron"
        && job[STATE_KEY] == next_run
        && job[SCHEDULE_EXPR_KEY] == job["schedule"]["expr"]
}
pub fn plan_hold(
    job: &mut Value,
    now: f64,
    seconds: f64,
    recover_consumed: bool,
    cadence: Option<f64>,
    next: impl FnOnce(&Value, &str, Option<&str>) -> Option<String>,
) -> bool {
    if !is_recurring(job) || job["state"] == "paused" {
        clear_state(job);
        return false;
    }
    let end = now + seconds + HOLD_SLACK_SECONDS;
    let natural = job["next_run_at"].as_str().and_then(parse_aware);
    let blocked = natural.is_none_or(|v| v < end);
    let cron = job["schedule"]["kind"] == "cron";
    let recover = cron
        && !blocked
        && recover_consumed
        && !super::jobs_normalize::truthy(&job[STATE_KEY])
        && cadence.is_some_and(|c| c > 0. && natural.unwrap() - end >= c / 2.);
    if !blocked && !recover {
        clear_state(job);
        return false;
    }
    let mut parked = utc_iso(end);
    if cron && blocked && !extra_fire::queued(job) {
        if let Some(n) =
            next(&job["schedule"], &parked, job["timezone"].as_str()).filter(|v| !v.is_empty())
        {
            parked = n
        }
    }
    clear_state(job);
    if recover {
        job[SCHEDULE_EXPR_KEY] = job["schedule"]["expr"].clone()
    }
    extra_fire::reschedule(job, &parked);
    job[STATE_KEY] = parked.into();
    true
}
crate::native::patterns::compiled!(RETRY_AFTER_PATTERN, r#"(?i)retry after (\d+)s"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        next_run_at,
        schedule || {},
        state,
        timezone,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Schedule {
        expr,
        kind,
    }
}

crate::native::inputs::checks! {
    Job {
        state_is_paused ["state"] eq => "paused",
    }
    Schedule {
        kind_is_cron ["kind"] eq => "cron",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn recovery_is_bound_to_schedule() {
        let mut j =
            json!({"schedule":{"kind":"cron","expr":"0 * * * *"},"next_run_at":utc_iso(3600.)});
        assert!(plan_hold(&mut j, 0., 300., true, Some(3600.), |_, _, _| {
            None
        }));
        assert!(is_recovery_fire(&j, &utc_iso(360.)));
        assert!(hold_active(&j, 359.));
        assert!(!hold_active(&j, 360.));
        j["schedule"]["expr"] = "changed".into();
        assert!(!is_recovery_fire(&j, &utc_iso(360.)));
        j["state"] = "paused".into();
        assert!(!plan_hold(&mut j, 0., 300., true, None, |_, _, _| None));
        assert!(j.get(STATE_KEY).is_none())
    }
}

/// Only classified, rate-limited authentication failures may park recurring jobs.
pub struct Failure<'a> {
    pub rate_limited_auth: bool,
    pub retry_after: Option<f64>,
    pub message: &'a str,
}
pub fn hold_seconds_from_failure<'a>(chain: impl IntoIterator<Item = Failure<'a>>) -> Option<f64> {
    let cause = chain
        .into_iter()
        .find(|failure| failure.rate_limited_auth)?;
    cause
        .retry_after
        .or_else(|| {
            let text = cause.message.to_ascii_lowercase();
            text.match_indices("retry after ")
                .find_map(|(start, prefix)| {
                    let rest = &text[start + prefix.len()..];
                    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                    if !rest[digits..].starts_with('s') {
                        return None;
                    }
                    rest[..digits].parse::<f64>().ok()
                })
        })
        .filter(|s| s.is_finite() && *s > 0.)
}
pub fn hold_notice(
    job: &Value,
    seconds: Option<f64>,
    now: f64,
    local_time: impl FnOnce(f64) -> String,
) -> String {
    let Some(seconds) = seconds.filter(|s| *s > 0. && s.is_finite() && is_recurring(job)) else {
        return String::new();
    };
    let end = local_time(now + seconds + HOLD_SLACK_SECONDS);
    format!("\nThe provider's usage window is closed for about {:.1}h. This job is held through {end} and resumes at the first safe opportunity afterwards; no further alerts are sent while the provider is unavailable.",seconds/3600.)
}
#[cfg(test)]
mod notice_tests {
    use super::*;
    #[test]
    fn quota_requires_classified_cause() {
        let failure = |rate_limited_auth, retry_after| Failure {
            rate_limited_auth,
            retry_after,
            message: "RETRY AFTER 3600S",
        };
        assert_eq!(hold_seconds_from_failure([failure(false, None)]), None);
        assert_eq!(
            hold_seconds_from_failure([failure(false, Some(5.)), failure(true, None)]),
            Some(3600.)
        );
        assert_eq!(hold_seconds_from_failure([failure(true, Some(0.))]), None);
        let j = serde_json::json!({"schedule":{"kind":"interval"}});
        assert!(hold_notice(&j, Some(3600.), 10., |t| t.to_string()).contains("through 3670 "));
    }
}
