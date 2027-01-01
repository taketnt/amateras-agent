use super::{
    emitter,
    events::{Kind, MonitoringEvent},
    gateway_health::GatewayHealthSnapshot,
    redaction::safe_instance_id,
};
use crate::cron::{
    jobs::{compute_next_run, CronStore},
    jobs_time::{oneshot_instant, parse_iso},
    occurrences::{get_catch_up_occurrence_count, spread_grace_seconds},
    store_health::StoreHealth,
};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
pub fn classify_cron_error(raw: &str) -> &'static str {
    let s = raw.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(*w));
    let auth = s
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|w| {
            matches!(
                w,
                "authentication"
                    | "authenticated"
                    | "authenticate"
                    | "authorization"
                    | "authorized"
                    | "authorize"
                    | "unauthorized"
                    | "forbidden"
                    | "bearer"
                    | "401"
                    | "403"
            )
        });
    let token = ["access token", "api token", "refresh token"]
        .iter()
        .any(|phrase| {
            s.match_indices(*phrase).any(|(i, _)| {
                let word = |c: char| c.is_alphanumeric() || c == '_';
                !s[..i].chars().next_back().is_some_and(word)
                    && !s[i + phrase.len()..].chars().next().is_some_and(word)
            })
        });
    if auth || token {
        "auth_failed"
    } else if has(&["rate limit", "429", "quota"]) {
        "rate_limited"
    } else if has(&["timeout", "timed out"]) {
        "timeout"
    } else if has(&["network", "connection", "dns", "socket", "unreachable"]) {
        "network_error"
    } else if has(&["dispatch", "executor"]) {
        "dispatch_failed"
    } else if has(&["interrupt", "owner exited", "restarted"]) {
        "interrupted"
    } else if s.contains("empty response") {
        "empty_response"
    } else if has(&["config", "missing", "invalid"]) {
        "invalid_config"
    } else {
        "unknown"
    }
}
fn timestamp(value: &Value) -> Option<(i64, bool)> {
    let s = value.as_str()?;
    let t = oneshot_instant(s, Some("UTC"))?;
    Some(((t * 1e6).round() as i64, parse_iso(s).is_some()))
}
fn duration_ms(record: &Value) -> Option<u64> {
    let (start, aware) =
        timestamp(&record["started_at"]).or_else(|| timestamp(&record["claimed_at"]))?;
    let (finish, aware_end) = timestamp(&record["finished_at"])?;
    (aware == aware_end).then(|| finish.saturating_sub(start).max(0) as u64 / 1000)
}
pub fn project_execution_event(record: &Value, delivery: Option<&str>) -> MonitoringEvent {
    let lower = |k: &str| {
        record[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .to_ascii_lowercase()
    };
    let status = lower("status");
    let source = lower("source");
    let error = matches!(status.as_str(), "failed" | "unknown")
        .then(|| classify_cron_error(record["error"].as_str().unwrap_or_default()));
    let status = match status.as_str() {
        "claimed" | "running" | "completed" | "failed" | "cancelled" | "missed" => status.as_str(),
        _ => "unknown",
    };
    let source = match source.as_str() {
        "builtin" | "direct" | "unknown" => source.as_str(),
        _ => "external",
    };
    let delivery = delivery.map(str::to_ascii_lowercase).filter(|s| {
        matches!(
            s.as_str(),
            "queued"
                | "delivered"
                | "failed"
                | "suppressed"
                | "suppressed_acked"
                | "not_configured"
        )
    });
    let job = record["job_id"].as_str().unwrap_or_default();
    MonitoringEvent::new(
        Kind::CronExecution,
        json!({"job_key":safe_instance_id(job),"status":status,"source":source,
        "duration_ms":duration_ms(record),"delivery_outcome":delivery,"error_class":error}),
    )
}
pub fn emit_execution_state(record: &Value, delivery: Option<&str>) {
    if record.as_object().is_none_or(|v| v.is_empty()) {
        return;
    }
    let event = project_execution_event(record, delivery);
    let terminal = matches!(
        event.fields()["status"].as_str(),
        Some("completed" | "failed" | "unknown" | "cancelled" | "missed")
    );
    let target = emitter::get_emitter();
    target.emit(event);
    if terminal {
        target.flush(Duration::from_secs(1));
    }
}
fn cadence(schedule: &Value, now: f64, zone: Option<&str>) -> Option<f64> {
    match schedule["kind"].as_str()? {
        "interval" => Some(schedule["minutes"].as_f64()? * 60.0),
        "cron" => {
            let first = oneshot_instant(&compute_next_run(schedule, now, zone)?, zone)?;
            let second = oneshot_instant(&compute_next_run(schedule, first, zone)?, zone)?;
            Some(second - first)
        }
        _ => None,
    }
}
pub fn is_overdue(job: &Value, now: f64) -> bool {
    if job["enabled"] == false || !job["schedule"].is_object() {
        return false;
    }
    let zone = job["timezone"].as_str().filter(|s| !s.is_empty());
    let Some(at) = job["next_run_at"]
        .as_str()
        .and_then(|s| oneshot_instant(s, zone))
    else {
        return false;
    };
    now - at > spread_grace_seconds(job, cadence(&job["schedule"], now, zone)) as f64
}
pub struct CronProbes<'a> {
    pub dir: &'a Path,
    pub store: &'a CronStore,
    pub health: &'a StoreHealth,
    pub heartbeat_age: Option<f64>,
    pub success_age: Option<f64>,
    pub running: Option<usize>,
}
pub fn build_cron_health_snapshot(input: &CronProbes<'_>, now: f64) -> GatewayHealthSnapshot {
    let mut out = GatewayHealthSnapshot::default();
    let mut metric = |name, value| out.add(name, value, &json!({}));
    for (key, age) in [
        (
            "amateras.cron.scheduler.heartbeat_age_seconds",
            input.heartbeat_age,
        ),
        (
            "amateras.cron.scheduler.last_success_age_seconds",
            input.success_age,
        ),
    ] {
        if let Some(n) = age.filter(|v| v.is_finite()) {
            metric(key, n.max(0.0));
        }
    }
    metric(
        "amateras.cron.scheduler.catch_up_occurrences",
        get_catch_up_occurrence_count(input.dir) as f64,
    );
    if let Ok(jobs) = input.store.list_jobs(true, true) {
        metric(
            "amateras.cron.jobs.enabled",
            jobs.iter().filter(|j| j["enabled"] != false).count() as f64,
        );
        metric(
            "amateras.cron.jobs.overdue",
            jobs.iter().filter(|j| is_overdue(j, now)).count() as f64,
        );
    }
    if let Some(n) = input.running {
        metric("amateras.cron.jobs.running", n as f64);
    }
    let records = input.health.degraded_records();
    metric(
        "amateras.cron.store.writable",
        u8::from(records.is_empty()) as f64,
    );
    metric(
        "amateras.cron.store.skipped_runs",
        records.iter().map(|r| r.skipped_runs() as f64).sum(),
    );
    out
}
crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        enabled => true,
        grace_minutes,
        next_run_at,
        schedule,
    }
    Record {
        claimed_at,
        error,
        finished_at,
        job_id,
        source || "unknown",
        started_at,
        status || "unknown",
    }
}

crate::native::inputs::normalized! {
    Record {
        source_lower ["source"] lower true true => "unknown",
        status_lower ["status"] lower true true => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cron_projection_is_bounded() {
        let record = json!({"status":"failed","error":"token count quota","job_id":"private-job",
            "claimed_at":"2025-01-01T00:00:00Z","finished_at":"2025-01-01T00:00:00.340Z"});
        let event = project_execution_event(&record, Some("unrecognized"));
        assert_eq!(event.fields()["duration_ms"], 340);
        assert_eq!(event.fields()["error_class"], "rate_limited");
        assert!(event.fields()["delivery_outcome"].is_null());
        assert!(!event.fields().to_string().contains("private-job"));
        assert_eq!(classify_cron_error("api token failed"), "auth_failed");
    }
}
