//! Bounded compression work. A commit already admitted must run to completion.
use super::conversation_compression_deadline::{compression_deadline_scope, monotonic_seconds};
use super::conversation_compression_fence::CompressionCommitFence;
use std::{
    cell::Cell,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{sync_channel, RecvTimeoutError},
        Arc,
    },
    thread,
    time::Duration,
};
pub const STALL_INTERRUPTED_FAILURE_CLASS: &str = "stall_interrupted";
static WORKERS: AtomicUsize = AtomicUsize::new(0);
thread_local! {static TIMED_OUT:Cell<bool>=const{Cell::new(false)};}
pub fn reset_context_compression_timeout_outcome() {
    TIMED_OUT.with(|v| v.set(false))
}
pub fn mark_context_compression_timed_out() {
    TIMED_OUT.with(|v| v.set(true))
}
pub fn context_compression_timed_out() -> bool {
    TIMED_OUT.with(Cell::get)
}
pub fn compression_attempt_stalled(
    fence: Option<&CompressionCommitFence>,
    started_at: f64,
    idle: f64,
) -> bool {
    idle > 0.0
        && fence.map_or_else(
            || monotonic_seconds() - started_at,
            CompressionCommitFence::seconds_since_progress,
        ) >= idle
}
pub fn stall_source_fingerprint(message_count: usize, tokens: usize, model: &str) -> String {
    format!("msgs={message_count}:tokens={tokens}:model={model}")
}

struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, Ordering::SeqCst);
    }
}
struct Admission(Arc<CompressionCommitFence>, bool);
impl Drop for Admission {
    fn drop(&mut self) {
        if self.1 {
            self.0.revoke_commit_admission();
        }
    }
}
#[derive(Default)]
struct Completion {
    done: bool,
    release_after_exit: bool,
}
struct WorkerGuard(
    Arc<CompressionCommitFence>,
    Arc<std::sync::Mutex<Completion>>,
);
impl Drop for WorkerGuard {
    fn drop(&mut self) {
        let release = {
            let mut state = self.1.lock().unwrap_or_else(|e| e.into_inner());
            state.done = true;
            state.release_after_exit
        };
        if release {
            self.0.allow_cancelled_lock_release();
            self.0.release_cancelled_compression_lock();
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TimeBudget {
    pub idle: f64,
    pub ceiling: f64,
    pub precommit_deadline: Option<f64>,
    pub hard_deadline: Option<f64>,
    pub exceeds_window: bool,
}
#[derive(Clone, Copy, Debug)]
pub enum WaitNotice {
    Saturated,
    Expired {
        elapsed: f64,
        progress_observed: bool,
        total_exhausted: bool,
    },
    CommitOverrun {
        elapsed: f64,
        ceiling: f64,
    },
}

pub fn run_compress_context_with_progress_timeout<T: Send + 'static>(
    budget: TimeBudget,
    fence: Arc<CompressionCommitFence>,
    worker: impl FnOnce(Arc<CompressionCommitFence>) -> T + Send + 'static,
    fallback: impl FnOnce() -> T,
    mut notify: impl FnMut(WaitNotice),
) -> Result<T, &'static str> {
    reset_context_compression_timeout_outcome();
    if !budget.idle.is_finite() || budget.idle <= 0.0 || !budget.ceiling.is_finite() {
        return Err("invalid compression timeout");
    }
    let start = monotonic_seconds();
    let ceiling = if budget.exceeds_window {
        budget.idle
    } else {
        budget.idle.max(budget.ceiling)
    };
    let deadline = budget
        .precommit_deadline
        .unwrap_or(start + ceiling)
        .min(budget.hard_deadline.unwrap_or(f64::INFINITY));
    if deadline <= start {
        fence.revoke_commit_admission();
        mark_context_compression_timed_out();
        return Ok(fallback());
    }
    let idle = budget.idle.min(deadline - start);
    fence.cap_deadline_monotonic(budget.hard_deadline);
    fence.set_precommit_deadline_monotonic(deadline)?;
    if WORKERS
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < 4).then_some(n + 1)
        })
        .is_err()
    {
        fence.revoke_commit_admission();
        notify(WaitNotice::Saturated);
        return Ok(fallback());
    }
    let slot = Slot;
    let mut guard = Admission(fence.clone(), true);
    let f = fence.clone();
    let completion = Arc::new(std::sync::Mutex::new(Completion::default()));
    let finished = completion.clone();
    let (tx, rx) = sync_channel(1);
    thread::Builder::new()
        .name("compression".into())
        .spawn(move || {
            let _slot = slot;
            let _cleanup = WorkerGuard(f.clone(), finished);
            let result = compression_deadline_scope(Some(f.clone()), || worker(f));
            let _ = tx.send(result);
        })
        .map_err(|_| "compression worker unavailable")?;
    loop {
        let left = fence.deadline_monotonic().unwrap_or(deadline) - monotonic_seconds();
        if left <= 0.0 {
            break;
        }
        let wait = (idle - fence.seconds_since_progress())
            .clamp(0.005, 30.0)
            .min(left);
        match rx.recv_timeout(Duration::from_secs_f64(wait)) {
            Ok(value) => {
                guard.1 = false;
                return Ok(value);
            }
            Err(RecvTimeoutError::Disconnected) => return Err("compression worker terminated"),
            Err(RecvTimeoutError::Timeout) => {
                if fence.deadline_exceeded() || fence.seconds_since_progress() >= idle {
                    break;
                }
            }
        }
    }
    mark_context_compression_timed_out();
    notify(WaitNotice::Expired {
        elapsed: monotonic_seconds() - start,
        progress_observed: fence.progress_observed(),
        total_exhausted: fence.deadline_exceeded(),
    });
    loop {
        if fence.commit_in_flight() {
            break;
        }
        match fence.try_cancel_before_commit() {
            Some(true) => {
                guard.1 = false;
                let exhausted = fence.deadline_exceeded();
                if exhausted {
                    fence.retain_compression_lock_until_worker_done();
                    let _ = rx.recv_timeout(Duration::from_secs_f64(ceiling.min(5.0)));
                }
                let release_now = {
                    let mut state = completion.lock().unwrap_or_else(|e| e.into_inner());
                    state.release_after_exit = exhausted && !state.done;
                    !state.release_after_exit
                };
                if release_now {
                    fence.allow_cancelled_lock_release();
                    fence.release_cancelled_compression_lock();
                }
                return Ok(fallback());
            }
            Some(false) => break,
            None => thread::sleep(Duration::from_millis(25)),
        }
    }
    let end = fence.deadline_monotonic().unwrap_or(deadline);
    let mut reported = false;
    loop {
        let now = monotonic_seconds();
        if now >= end && !reported {
            reported = true;
            notify(WaitNotice::CommitOverrun {
                elapsed: now - start,
                ceiling: end - start,
            });
        }
        let remaining = if now < end {
            (end - now).min(30.0)
        } else {
            ceiling.clamp(0.05, 30.0)
        };
        match rx.recv_timeout(Duration::from_secs_f64(remaining)) {
            Ok(value) => {
                guard.1 = false;
                return Ok(value);
            }
            Err(RecvTimeoutError::Disconnected) => return Err("compression commit terminated"),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        api_mode,
        base_url || "",
        model || "",
        provider || "",
        timeout,
        transport || "",
    }
}

pub const COMMIT_OVERRUN_WAIT_SLICE_SECONDS: f64 = 30.0;
pub const CANCELLED_WORKER_TEARDOWN_GRACE_SECONDS: f64 = 5.0;
pub const COMPRESS_EXECUTOR_MAX_WORKERS: usize = 4;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Attributes {
        context_compression_timeout_state ["_context_compression_timeout_state"],
    }
    Route {
        deterministic,
        timeout,
    }
}

crate::native::inputs::required! {
    Route {
        label,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        api_mode_or_transport ["api_mode", "transport"],
    }
}

crate::native::inputs::assign! {
    Attributes {
        set_context_compression_timeout_state ["_context_compression_timeout_state"],
    }
}

crate::native::inputs::checks! {
    Route {
        deterministic_is_true ["deterministic"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Entry {
        base_url_strip ["base_url"] trim true true => "",
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
        transport_strip ["transport"] trim false true => "",
    }
}
