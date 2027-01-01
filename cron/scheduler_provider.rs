//! In-process cron ticker, multiplexing and missed external dispatch checks.
use super::{
    jobs::is_job_runnable, jobs_time::parse_aware, scheduler_thread::SupervisedTickerThread,
};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

pub const DEFAULT_MISFIRE_GRACE_MINUTES: f64 = 10.0;
pub fn backoff_wait_seconds(interval: f64, failures: u32) -> f64 {
    if failures == 0 {
        return interval;
    }
    (interval * 2.0_f64.powi((failures - 1).min(1023) as i32)).min(900.0)
}

pub fn cron_registry_profile_count(active: &str, profiles: &[String]) -> usize {
    let mut names: HashSet<&str> = profiles.iter().map(String::as_str).collect();
    names.insert(if active.is_empty() { "default" } else { active });
    names.len()
}

pub fn scheduler_for_profile_mode(configured: &str, multiplex: bool) -> &str {
    if multiplex || configured.trim().is_empty() {
        "builtin"
    } else {
        configured
    }
}

pub trait CronScheduler {
    type Claim;
    fn in_process(&self) -> bool;
    fn claim_fire(&self, id: &str) -> Result<Option<Self::Claim>, String>;
    /// Dispatch the existing claim. Never create a second claim on failure.
    fn fire_claimed(&self, claim: Self::Claim) -> Result<(), String>;
    fn unregister_job(&self, id: &str) -> Result<(), String>;
}

pub fn fire_overdue_jobs<S: CronScheduler>(
    scheduler: &S,
    jobs: &[Value],
    now: f64,
    grace_minutes: f64,
    once_grace_seconds: f64,
    paused: bool,
) -> usize {
    if paused
        || scheduler.in_process()
        || !now.is_finite()
        || !grace_minutes.is_finite()
        || grace_minutes <= 0.0
    {
        return 0;
    }
    let mut fired = 0;
    for job in jobs {
        if !is_job_runnable(job) {
            continue;
        }
        let Some(due) = job["next_run_at"].as_str().and_then(parse_aware) else {
            continue;
        };
        let elapsed = now - due;
        if elapsed < grace_minutes * 60.0
            || (job["schedule"]["kind"] == "once" && elapsed > once_grace_seconds)
        {
            continue;
        }
        let Some(id) = job["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Ok(Some(claim)) = scheduler.claim_fire(id) {
            if scheduler.fire_claimed(claim).is_ok() {
                fired += 1;
            }
        }
    }
    fired
}

pub trait Ticker: Send + Sync + 'static {
    fn profiles(&self) -> Vec<PathBuf>;
    fn recover(&self, home: &std::path::Path);
    fn tick(&self, home: &std::path::Path) -> std::io::Result<()>;
    fn descriptor_exhausted(&self, error: &std::io::Error) -> bool;
    fn reclaim_descriptors(&self);
}

pub fn start_ticker(
    host: Arc<dyn Ticker>,
    interval: Duration,
    stop: Arc<AtomicBool>,
) -> std::io::Result<SupervisedTickerThread> {
    let shutdown = stop.clone();
    let mut thread = SupervisedTickerThread::new(
        move || {
            let mut failures = 0_u32;
            let mut known = HashSet::new();
            while !shutdown.load(Ordering::Acquire) {
                let started = Instant::now();
                let mut exhausted = false;
                let mut cycle = HashSet::new();
                for home in host.profiles() {
                    if shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    if !home.is_dir() || !cycle.insert(home.clone()) {
                        continue;
                    }
                    if !known.contains(&home) {
                        host.recover(&home);
                    }
                    if let Err(e) = host.tick(&home) {
                        exhausted |= host.descriptor_exhausted(&e);
                    }
                }
                known = cycle;
                failures = if exhausted {
                    host.reclaim_descriptors();
                    failures.saturating_add(1)
                } else {
                    0
                };
                let wait = Duration::from_secs_f64(backoff_wait_seconds(
                    interval.as_secs_f64().max(0.01),
                    failures,
                ));
                while !shutdown.load(Ordering::Acquire) {
                    let left = wait.saturating_sub(started.elapsed());
                    if left.is_zero() {
                        break;
                    }
                    std::thread::sleep(left.min(Duration::from_millis(100)));
                }
            }
        },
        stop,
        "cron-scheduler",
    );
    thread.start()?;
    Ok(thread)
}

crate::hermes_cli::config::readers! {
    LoadConfig {
        cron_provider ["cron", "provider"] => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        name || "unnamed",
        next_run_at,
        schedule || {},
    }
}

pub const EMFILE_BACKOFF_MAX_SECONDS: usize = 15 * 60;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ClaimedJob {
        scheduled_instant ["_scheduled_instant"],
    }
}

crate::native::inputs::required! {
    Execution {
        id,
    }
    Job {
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Schedule {
        kind || "",
    }
}

crate::native::inputs::assign! {
    ClaimedJob {
        set_execution_id ["execution_id"],
    }
    ClaimKwargs {
        set_force ["force"] => true,
        set_manual ["manual"] => true,
        set_occurrence ["occurrence"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_and_backoff_bounds() {
        assert_eq!(backoff_wait_seconds(30.0, 2), 60.0);
        assert_eq!(backoff_wait_seconds(30.0, u32::MAX), 900.0);
        assert_eq!(
            cron_registry_profile_count("a", &["a".into(), "b".into()]),
            2
        );
        assert_eq!(scheduler_for_profile_mode("external", true), "builtin");
    }
}
