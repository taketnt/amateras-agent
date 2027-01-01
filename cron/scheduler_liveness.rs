//! Idle workers stop renewing their execution row. Busy workers continue to
//! report owner progress even when the external firer owns the durable row.
use super::{executions::Ledger, jobs_time::now_epoch};
use serde_json::Value;
use std::{
    collections::HashMap,
    io,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

pub static OWNER_PROGRESS: LazyLock<Mutex<HashMap<String, f64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TripSample {
    pub idle_s: f64,
    pub raw_idle_s: f64,
}

/// wait_for_stop is an interruptible wait. The awake-time meter discounts
/// host suspension from the wall clock before deciding to interrupt.
pub fn inactivity_watchdog_loop<E>(
    mut get_idle_seconds: impl FnMut() -> Result<f64, E>,
    limit_s: f64,
    poll: Duration,
    mut wait_for_stop: impl FnMut(Duration) -> bool,
    mut future_done: impl FnMut() -> bool,
    mut measure_awake: impl FnMut(f64) -> f64,
) -> Option<TripSample> {
    while !wait_for_stop(poll) {
        if future_done() {
            return None;
        }
        let raw_idle_s = get_idle_seconds().unwrap_or(0.0);
        let idle_s = measure_awake(raw_idle_s);
        if idle_s >= limit_s {
            return Some(TripSample { idle_s, raw_idle_s });
        }
    }
    None
}

pub fn raise_inactivity_timeout(
    activity: &Value,
    job_name: &str,
    limit_s: f64,
    tripped_idle: Option<f64>,
    hard_interrupt: impl FnOnce(&str, &str),
) -> io::Error {
    let desc = activity["last_activity_desc"].as_str().unwrap_or("unknown");
    let rechecked = activity["seconds_since_activity"].as_f64().unwrap_or(0.0);
    let idle = tripped_idle.unwrap_or(rechecked);
    eprintln!("Job {job_name:?} idle {idle:.0}s (limit {limit_s:.0}s, rechecked {rechecked:.0}s), last activity {desc:?}, iteration {}/{}, tool {}",
        activity["api_call_count"].as_u64().unwrap_or_default(),activity["max_iterations"].as_u64().unwrap_or_default(),activity["current_tool"].as_str().unwrap_or("none"));
    hard_interrupt(
        "Cron job timed out (inactivity)",
        "cron inactivity watchdog",
    );
    io::Error::new(io::ErrorKind::TimedOut,format!("Cron job '{job_name}' idle for {idle:.0}s (limit {limit_s:.0}s) — last activity: {desc}"))
}

pub struct ExecutionProgressStamper {
    execution_id: String,
    job_name: String,
    every: Duration,
    last: Instant,
}
impl ExecutionProgressStamper {
    pub fn new(execution_id: &str, job_name: &str, every: Duration) -> Self {
        Self {
            execution_id: execution_id.into(),
            job_name: job_name.into(),
            every,
            last: Instant::now(),
        }
    }
    pub fn tick(&mut self, ledger: &Ledger, idle_seconds: impl FnOnce() -> f64) {
        self.tick_at(Instant::now(), idle_seconds, |id| {
            ledger.touch_execution_progress(id)
        });
    }
    fn tick_at(
        &mut self,
        now: Instant,
        idle_seconds: impl FnOnce() -> f64,
        touch: impl FnOnce(&str) -> rusqlite::Result<bool>,
    ) {
        if self.execution_id.is_empty()
            || now.duration_since(self.last) < self.every
            || idle_seconds() >= self.every.as_secs_f64()
        {
            return;
        }
        self.last = now;
        OWNER_PROGRESS
            .lock()
            .unwrap()
            .insert(self.execution_id.clone(), now_epoch());
        if let Err(e) = touch(&self.execution_id) {
            eprintln!(
                "Could not record execution progress for {:?}: {e}",
                self.job_name
            );
        }
    }
}

crate::native::inputs::assign! {
    TripSample {
        set_idle_s ["idle_s"],
        set_raw_idle_s ["raw_idle_s"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn suspension_and_bad_idle_samples_do_not_trigger_early() {
        let mut samples = [Err(()), Ok(100.0), Ok(120.0)].into_iter();
        let sample = inactivity_watchdog_loop(
            || samples.next().unwrap(),
            20.0,
            Duration::ZERO,
            |_| false,
            || false,
            |idle| (idle - 100.0).max(0.0),
        )
        .unwrap();
        assert_eq!(
            sample,
            TripSample {
                idle_s: 20.0,
                raw_idle_s: 120.0
            }
        );
        let mut interrupted = false;
        let e = raise_inactivity_timeout(
            &json!({"seconds_since_activity":0}),
            "name",
            20.0,
            Some(sample.idle_s),
            |_, _| interrupted = true,
        );
        assert!(interrupted);
        assert!(e.to_string().contains("idle for 20s"));
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
    }
    #[test]
    fn stamp_only_recent_activity_and_keep_owner_signal_when_fenced() {
        let mut stamp = ExecutionProgressStamper::new("test-stamp", "job", Duration::from_secs(3));
        let start = stamp.last;
        stamp.tick_at(start, || panic!(), |_| panic!());
        let next = start + Duration::from_secs(3);
        stamp.tick_at(next, || 3.0, |_| panic!());
        assert_eq!(stamp.last, start);
        stamp.tick_at(next, || 2.0, |_| Ok(false));
        assert_eq!(stamp.last, next);
        assert!(OWNER_PROGRESS
            .lock()
            .unwrap()
            .remove("test-stamp")
            .is_some());
    }
}
