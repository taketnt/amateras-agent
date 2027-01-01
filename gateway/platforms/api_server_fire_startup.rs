//! Non-blocking cron admission. Reevaluate the runner after each wait.
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub const FIRE_STARTUP_WAIT_SECONDS: f64 = 7.0;
pub const POLL_INTERVAL: Duration = Duration::from_millis(100);
#[derive(Clone, Copy)]
pub struct RunnerState {
    pub running: bool,
    pub draining: bool,
    pub external_drain_active: bool,
}
impl Default for RunnerState {
    fn default() -> Self {
        Self {
            running: true,
            draining: false,
            external_drain_active: false,
        }
    }
}
pub fn runner_is_draining(r: RunnerState) -> bool {
    r.draining || r.external_drain_active
}
pub fn startup_verdict(r: RunnerState) -> Option<bool> {
    if runner_is_draining(r) {
        Some(false)
    } else {
        r.running.then_some(true)
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Admission {
    Ready,
    Wait(Duration),
    Refused {
        status: u16,
        headers: Value,
        body: Value,
    },
}
pub fn refuse_until_started(
    runner: Option<RunnerState>,
    job_id: &str,
    received_at: Instant,
    now: Instant,
) -> Admission {
    let Some(r) = runner else {
        return Admission::Ready;
    };
    let left = Duration::from_secs_f64(FIRE_STARTUP_WAIT_SECONDS)
        .saturating_sub(now.saturating_duration_since(received_at));
    match startup_verdict(r) {
        Some(true) => Admission::Ready,
        None if !left.is_zero() => Admission::Wait(POLL_INTERVAL),
        _ => Admission::Refused {
            status: 503,
            headers: json!({"Retry-After":"60"}),
            body: json!({"error":"gateway unreachable; retry","job_id":job_id}),
        },
    }
}
pub fn live_adapters_once_started<T>(
    runner: Option<RunnerState>,
    job_id: &str,
    received_at: Instant,
    now: Instant,
    adapters: Option<T>,
) -> Result<Option<T>, Admission> {
    match refuse_until_started(runner, job_id, received_at, now) {
        Admission::Ready => Ok(if runner.is_some() { adapters } else { None }),
        other => Err(other),
    }
}

#[test]
fn unspecified_running_is_ready_but_drain_always_refuses() {
    let start = Instant::now();
    let mut r = RunnerState::default();
    assert_eq!(startup_verdict(r), Some(true));
    r.running = false;
    assert_eq!(
        refuse_until_started(Some(r), "j", start, start),
        Admission::Wait(POLL_INTERVAL)
    );
    let refusal = Admission::Refused {
        status: 503,
        headers: json!({"Retry-After":"60"}),
        body: json!({"error":"gateway unreachable; retry","job_id":"j"}),
    };
    assert_eq!(
        refuse_until_started(Some(r), "j", start, start + Duration::from_secs(7)),
        refusal
    );
    r.running = true;
    r.external_drain_active = true;
    assert_eq!(refuse_until_started(Some(r), "j", start, start), refusal);
    assert_eq!(
        live_adapters_once_started(None, "j", start, start, Some(1)),
        Ok(None)
    );
}

pub const POLL_SECONDS: f64 = 0.1;
