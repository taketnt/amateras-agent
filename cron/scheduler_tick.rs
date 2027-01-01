//! Admission, maintenance and guarded submission for one scheduler scan.
use super::constants::is_recurring;
use serde_json::Value;
use std::{
    io,
    sync::Mutex,
    time::{Duration, Instant},
};

pub const YIELD_LOG_INTERVAL_SECONDS: u64 = 3600;
static LAST_YIELD: Mutex<Option<(String, Instant)>> = Mutex::new(None);
fn log_tick_yield_once(reason: String) {
    let mut last = LAST_YIELD.lock().unwrap();
    if last.as_ref().is_none_or(|(prev, at)| {
        prev != &reason || at.elapsed() >= Duration::from_secs(YIELD_LOG_INTERVAL_SECONDS)
    }) {
        eprintln!("Cron tick yielded to a newer gateway ({reason}). Restart this process to reclaim ticks.");
    }
    *last = Some((reason, Instant::now()));
}

#[derive(Debug)]
pub enum TickError {
    Yielded { boot: String, disk: String },
    Io(io::Error),
    Runtime(String),
}
impl From<io::Error> for TickError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<String> for TickError {
    fn from(e: String) -> Self {
        Self::Runtime(e)
    }
}

#[derive(Clone, Copy)]
pub struct TickOptions {
    pub sync: bool,
    pub headless: bool,
    pub verbose: bool,
}
impl Default for TickOptions {
    fn default() -> Self {
        Self {
            sync: true,
            headless: false,
            verbose: true,
        }
    }
}

/// Both guards are held until the tick returns. The runtime supplies the
/// process-wide worker pool and its per-job duplicate-submission guard.
pub trait TickRuntime {
    type Admission<'a>
    where
        Self: 'a;
    type Lock<'a>
    where
        Self: 'a;
    type Future;
    fn runs_elsewhere(&self) -> bool;
    fn admit(&self) -> Option<Self::Admission<'_>>;
    fn stale_gateway(&self) -> Option<(String, String)>;
    fn acquire_tick_lock(&self) -> io::Result<Option<Self::Lock<'_>>>;
    fn unwritable(&self, error: &io::Error) -> bool;
    fn note_unwritable(&self, error: &io::Error, phase: &str, skipped: &[Value]);
    fn emergency_paused(&self) -> bool;
    fn can_dispatch(&self) -> bool;
    fn reconcile_pending(&self, allow_connect: bool) -> Result<(), String>;
    fn drain_legacy_pending(&self) -> Result<(), String>;
    fn reap_dead_owners(&self) -> Result<(), String>;
    fn worktree_maintenance(&self) -> Result<(), String>;
    fn due_jobs(&self) -> Result<Vec<Value>, String>;
    fn sweep_stale_inflight(&self, due: &[Value]);
    fn refuse_agent_jobs_without_gateway(&self, due: Vec<Value>) -> Result<Vec<Value>, String>;
    fn recheck_idle(&self);
    fn dispatch_blocked(&self, due: &[Value]) -> bool;
    fn advance_next_runs(&self, ids: &[&str]) -> io::Result<()>;
    fn submit_with_guard(&self, job: Value, verbose: bool) -> Option<Self::Future>;
    fn wait_for_result(&self, task: Self::Future) -> Result<bool, String>;
    fn sweep_orphans(&self);
    fn sweep_when_done(&self, tasks: Vec<Self::Future>);
}
pub fn tick(runtime: &impl TickRuntime, options: TickOptions) -> Result<usize, TickError> {
    if runtime.runs_elsewhere() {
        return Ok(0);
    }
    let Some(_admission) = runtime.admit() else {
        return Ok(0);
    };
    if let Some((boot, disk)) = runtime.stale_gateway() {
        log_tick_yield_once(format!("boot={boot} disk={disk}"));
        return Err(TickError::Yielded { boot, disk });
    }
    let _lock = match runtime.acquire_tick_lock() {
        Ok(Some(lock)) => lock,
        Ok(None) => return Ok(0),
        Err(e) if runtime.unwritable(&e) => {
            runtime.note_unwritable(&e, "lock", &[]);
            runtime.sweep_orphans();
            return Ok(0);
        }
        Err(e) => return Err(e.into()),
    };
    if runtime.emergency_paused() || !runtime.can_dispatch() {
        return Ok(0);
    }
    runtime.reconcile_pending(!options.headless)?;
    if runtime.drain_legacy_pending().is_err() {
        eprintln!("Legacy Bot Chat pending drain failed.")
    }
    runtime.reap_dead_owners()?;
    let _ = runtime.worktree_maintenance();
    let mut due = runtime.due_jobs()?;
    runtime.sweep_stale_inflight(&due);
    if options.headless {
        due = runtime.refuse_agent_jobs_without_gateway(due)?
    }
    if due.is_empty() {
        runtime.recheck_idle();
        runtime.sweep_orphans();
        return Ok(0);
    }
    if runtime.dispatch_blocked(&due) {
        runtime.sweep_orphans();
        return Ok(0);
    }
    let ids = due
        .iter()
        .map(|j| j["id"].as_str().ok_or_else(|| "missing job id".to_owned()))
        .collect::<Result<Vec<_>, _>>()?;
    if let Err(e) = runtime.advance_next_runs(&ids) {
        let (skipped, remaining) = partition_recurring(due);
        runtime.note_unwritable(&e, "advance", &skipped);
        due = remaining;
    }
    if due.is_empty() {
        runtime.sweep_orphans();
        return Ok(0);
    }
    let tasks = due
        .into_iter()
        .filter_map(|job| runtime.submit_with_guard(job, options.verbose))
        .collect::<Vec<_>>();
    if options.sync {
        let success = tasks
            .into_iter()
            .map(|task| runtime.wait_for_result(task))
            .filter(|v| matches!(v, Ok(true)))
            .count();
        runtime.sweep_orphans();
        Ok(success)
    } else {
        let count = tasks.len();
        runtime.sweep_when_done(tasks);
        Ok(count)
    }
}
fn partition_recurring(due: Vec<Value>) -> (Vec<Value>, Vec<Value>) {
    due.into_iter().partition(is_recurring)
}
crate::native::inputs::required! {
    Job {
        id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn advance_failure_preserves_only_one_shots() {
        let due = ["cron", "once", "interval"]
            .into_iter()
            .map(|kind| json!({"schedule":{"kind":kind}}))
            .collect();
        let (skipped, kept) = partition_recurring(due);
        assert_eq!(skipped.len(), 2);
        assert_eq!(kept[0]["schedule"]["kind"], "once");
    }
}
