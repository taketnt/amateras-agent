//! Monotonic timeouts. Legacy environment values are supplied by the host.
use serde_json::Value;
use std::{
    fmt,
    future::{poll_fn, Future},
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
    sync::{mpsc, Arc, Mutex},
    task::{Poll, Waker},
    thread,
    time::{Duration, Instant},
};

pub const MAX_SAFE_TIMEOUT_S: f64 = if cfg!(windows) {
    (u32::MAX - 1000) as f64 / 1000.0
} else {
    31_536_000.0
};

#[derive(Debug)]
pub struct DeadlineExpired {
    pub label: String,
    pub timeout_s: f64,
}
impl fmt::Display for DeadlineExpired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "deadline expired after {:.1}s: {}",
            self.timeout_s, self.label
        )
    }
}
impl std::error::Error for DeadlineExpired {}

#[derive(Debug)]
pub struct BoundedResult<T> {
    pub timed_out: bool,
    pub value: Option<T>,
    pub elapsed_s: f64,
    pub timeout_s: Option<f64>,
    pub label: String,
}

pub fn clamp_timeout(timeout: Option<f64>) -> Option<f64> {
    timeout
        .filter(|n| *n > 0.0)
        .map(|n| n.min(MAX_SAFE_TIMEOUT_S))
}

pub fn resolve_timeout(
    config: &Value,
    key: &str,
    default: Option<f64>,
    env_value: Option<&str>,
) -> Option<f64> {
    let node = key
        .split('.')
        .try_fold(&config["timeouts"], |v, k| v.get(k));
    if let Some(n) = node
        .and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))
        .filter(|v| !v.is_nan())
    {
        return clamp_timeout(Some(n));
    }
    clamp_timeout(env_value.and_then(|s| s.trim().parse().ok()).or(default))
}

pub fn poll_until<T>(
    mut predicate: impl FnMut() -> Option<T>,
    timeout: Duration,
    interval: Duration,
) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(v) = predicate() {
            return Some(v);
        }
        let left = timeout.saturating_sub(start.elapsed());
        if left.is_zero() {
            return None;
        }
        thread::sleep(interval.min(left));
    }
}

pub trait SuspectableBackend {
    fn mark_suspect(&self, reason: &str);
}

fn finish<T>(
    start: Instant,
    value: Option<T>,
    timeout_s: Option<f64>,
    label: &str,
    backend: Option<&dyn SuspectableBackend>,
) -> BoundedResult<T> {
    if let (None, Some(t), Some(b)) = (&value, timeout_s, backend) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            b.mark_suspect(&format!("{label} timed out after {t:.1}s"))
        }));
    }
    BoundedResult {
        timed_out: value.is_none(),
        value,
        elapsed_s: start.elapsed().as_secs_f64(),
        timeout_s,
        label: label.into(),
    }
}

pub fn run_bounded_sync<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    timeout: Option<f64>,
    label: &str,
    on_timeout: Option<&mut dyn FnMut()>,
    backend: Option<&dyn SuspectableBackend>,
) -> BoundedResult<T> {
    let start = Instant::now();
    let timeout = clamp_timeout(timeout);
    let Some(t) = timeout else {
        return finish(start, Some(work()), None, label, backend);
    };
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(catch_unwind(AssertUnwindSafe(work)));
    });
    let left = Duration::from_secs_f64(t).saturating_sub(start.elapsed());
    let result = match rx.recv_timeout(left) {
        Ok(Ok(v)) => Some(v),
        Ok(Err(e)) => resume_unwind(e),
        Err(_) => None,
    };
    let mut result = finish(start, result, timeout, label, backend);
    if result.timed_out {
        if let Some(cleanup) = on_timeout {
            let _ = catch_unwind(AssertUnwindSafe(cleanup));
        }
        result.elapsed_s = start.elapsed().as_secs_f64();
    }
    result
}

#[derive(Default)]
struct Timer {
    elapsed: bool,
    wake: Option<Waker>,
}

pub async fn run_bounded_async<F: Future>(
    work: F,
    timeout: Option<f64>,
    label: &str,
    on_abandon: Option<Box<dyn FnOnce() + Send>>,
    backend: Option<&dyn SuspectableBackend>,
) -> BoundedResult<F::Output> {
    let start = Instant::now();
    let timeout = clamp_timeout(timeout);
    let Some(t) = timeout else {
        return finish(start, Some(work.await), None, label, backend);
    };
    let timer = Arc::new(Mutex::new(Timer::default()));
    let worker = timer.clone();
    let (cancel, rx) = mpsc::channel::<()>();
    let duration = Duration::from_secs_f64(t);
    let name = label.to_owned();
    thread::spawn(move || {
        if rx.recv_timeout(duration.saturating_sub(start.elapsed()))
            != Err(mpsc::RecvTimeoutError::Timeout)
        {
            return;
        }
        let wake = {
            let mut timer = worker.lock().unwrap_or_else(|e| e.into_inner());
            timer.elapsed = true;
            timer.wake.take()
        };
        if let Some(w) = wake {
            w.wake();
        }
        if rx.recv_timeout(Duration::from_secs(5)) == Err(mpsc::RecvTimeoutError::Timeout) {
            eprintln!("Deadline expired but the executor has not responded: {name}");
        }
    });
    let mut work = Box::pin(work);
    let value = poll_fn(|cx| {
        if let Poll::Ready(v) = work.as_mut().poll(cx) {
            return Poll::Ready(Some(v));
        }
        let mut timer = timer.lock().unwrap_or_else(|e| e.into_inner());
        if timer.elapsed || start.elapsed() >= duration {
            return Poll::Ready(None);
        }
        timer.wake = Some(cx.waker().clone());
        Poll::Pending
    })
    .await;
    drop(cancel);
    drop(work);
    if value.is_none() {
        if let Some(cleanup) = on_abandon {
            thread::spawn(cleanup);
        }
    }
    finish(start, value, timeout, label, backend)
}

/// The host checks process identity before each operation to avoid signalling reused PIDs.
pub trait ProcessTree {
    type Handle: Clone + Eq;
    fn current(&self, target: &Self::Handle) -> bool;
    fn descendants(&self, root: &Self::Handle) -> Vec<Self::Handle>;
    fn suspend(&self, target: &Self::Handle, deadline: Instant) -> bool;
    fn resume(&self, target: &Self::Handle);
    fn signal(&self, target: &Self::Handle, signal: i32, group_if_leader: bool) -> bool;
}

pub fn kill_process_tree<P: ProcessTree>(ops: &P, root: &P::Handle, signal: Option<i32>) -> bool {
    if ops.current(root) {
        return false;
    }
    let sig = signal.unwrap_or(9);
    let mut children = ops.descendants(root);
    let mut stopped: Vec<P::Handle> = Vec::new();
    let result = catch_unwind(AssertUnwindSafe(|| {
        if sig == 9 {
            let deadline = Instant::now() + Duration::from_secs(1);
            let mut index = 0;
            while index <= children.len() && Instant::now() < deadline {
                let item = if index == 0 {
                    root
                } else {
                    &children[index - 1]
                };
                if !ops.current(item) && ops.suspend(item, deadline) {
                    stopped.push((*item).clone());
                }
                index += 1;
                if index == 1 || index > children.len() {
                    for child in ops.descendants(root) {
                        if child != *root && !children.contains(&child) {
                            children.push(child);
                        }
                    }
                }
            }
        }
        let mut sent = false;
        for child in children.iter().rev() {
            if !ops.current(child) {
                sent |= ops.signal(child, sig, false);
            }
        }
        ops.signal(root, sig, true) || sent
    }));
    for item in stopped {
        ops.resume(&item);
    }
    result.unwrap_or_else(|e| resume_unwind(e))
}

pub const LOOP_BLOCKED_DUMP_GRACE_S: f64 = 5.0;
pub const BOUNDED_SYNC_WAIT_SLICE_S: f64 = 0.2;

crate::native::inputs::required! {
    Box {
        exc,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Box {
        exc ["exc"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Box {
        value,
    }
}

crate::native::inputs::assign! {
    Box {
        set_exc ["exc"],
        set_value ["value"],
    }
}
