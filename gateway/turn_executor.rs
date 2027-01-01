//! Off-loop worker creation, warm-worker reuse and cancellation before dispatch.
use super::turn_thread_reset::reset_reused_thread_state;
use std::{
    collections::VecDeque,
    future::Future,
    panic::{catch_unwind, AssertUnwindSafe},
    pin::Pin,
    sync::{mpsc, Arc, Condvar, Mutex, MutexGuard},
    task::{Context, Poll, Waker},
    thread,
    time::{Duration, Instant},
};
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutorError {
    Shutdown,
    Cancelled,
    SpawnFailed,
    Panicked,
}
type Output<T> = Result<T, ExecutorError>;
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
struct State<T> {
    started: bool,
    result: Option<Output<T>>,
    waker: Option<Waker>,
}
struct Promise<T> {
    state: Mutex<State<T>>,
    ready: Condvar,
}
pub struct Task<T>(Arc<Promise<T>>);
impl<T> Promise<T> {
    fn complete(&self, value: Output<T>) {
        let wake = {
            let mut s = lock(&self.state);
            if s.result.is_some() {
                return;
            }
            s.result = Some(value);
            s.waker.take()
        };
        self.ready.notify_all();
        if let Some(w) = wake {
            w.wake()
        }
    }
}
impl<T> Task<T> {
    pub fn cancel(&self) -> bool {
        let wake = {
            let mut s = lock(&self.0.state);
            if s.started || s.result.is_some() {
                return false;
            }
            s.result = Some(Err(ExecutorError::Cancelled));
            s.waker.take()
        };
        self.0.ready.notify_all();
        if let Some(w) = wake {
            w.wake()
        }
        true
    }
    pub fn wait(self) -> Output<T> {
        let mut state = lock(&self.0.state);
        loop {
            if let Some(result) = state.result.take() {
                state.started = true;
                return result;
            }
            state = self.0.ready.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}
impl<T> Future for Task<T> {
    type Output = Result<T, ExecutorError>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = lock(&self.0.state);
        if let Some(result) = state.result.take() {
            state.started = true;
            return Poll::Ready(result);
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}
type Job = Box<dyn FnOnce(Option<ExecutorError>) + Send>;
#[derive(Default)]
struct Pool {
    shutdown: bool,
    cancel: bool,
    workers: usize,
    active: usize,
    serial: u64,
    idle: Vec<(u64, mpsc::Sender<Job>)>,
    queue: VecDeque<Job>,
}
struct Shared {
    pool: Mutex<Pool>,
    changed: Condvar,
    limit: usize,
    prefix: String,
    idle_timeout: Duration,
}
pub struct TurnExecutor {
    inner: Arc<Shared>,
}
impl TurnExecutor {
    pub fn new(
        prefix: &str,
        max_workers: Option<usize>,
        idle_timeout: Duration,
    ) -> std::io::Result<Self> {
        let inner = Arc::new(Shared {
            pool: Mutex::default(),
            changed: Condvar::new(),
            limit: max_workers.unwrap_or(usize::MAX).max(1),
            prefix: prefix.into(),
            idle_timeout,
        });
        let starter = inner.clone();
        thread::Builder::new()
            .name(format!("{prefix}_starter"))
            .spawn(move || dispatch(starter))?;
        Ok(Self { inner })
    }
    pub fn submit<T: Send + 'static>(
        &self,
        run: impl FnOnce() -> T + Send + 'static,
    ) -> Output<Task<T>> {
        let promise = Arc::new(Promise {
            state: Mutex::new(State {
                started: false,
                result: None,
                waker: None,
            }),
            ready: Condvar::new(),
        });
        let task = Task(promise.clone());
        let job: Job = Box::new(move |error| {
            {
                let mut state = lock(&promise.state);
                if state.started || state.result.is_some() {
                    return;
                }
                state.started = true;
            }
            let result = match error {
                Some(e) => Err(e),
                None => catch_unwind(AssertUnwindSafe(run)).map_err(|_| ExecutorError::Panicked),
            };
            promise.complete(result);
        });
        let mut p = lock(&self.inner.pool);
        if p.shutdown {
            return Err(ExecutorError::Shutdown);
        }
        p.queue.push_back(job);
        self.inner.changed.notify_all();
        Ok(task)
    }
    pub fn shutdown(&self, cancel_queued: bool) {
        let mut p = lock(&self.inner.pool);
        p.shutdown = true;
        p.cancel |= cancel_queued;
        self.inner.changed.notify_all();
    }
    pub fn drain(&self, timeout: Duration) -> usize {
        let start = Instant::now();
        let mut p = lock(&self.inner.pool);
        loop {
            let count = p.active + p.queue.len();
            if count == 0 || start.elapsed() >= timeout {
                return count;
            }
            p = self
                .inner
                .changed
                .wait_timeout(p, timeout.saturating_sub(start.elapsed()))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}
impl Drop for TurnExecutor {
    fn drop(&mut self) {
        self.shutdown(false)
    }
}
pub fn drain_workers<'a>(
    workers: impl IntoIterator<Item = &'a TurnExecutor>,
    timeout: Duration,
) -> usize {
    let start = Instant::now();
    workers
        .into_iter()
        .map(|w| w.drain(timeout.saturating_sub(start.elapsed())))
        .sum()
}
fn dispatch(shared: Arc<Shared>) {
    loop {
        let mut p = lock(&shared.pool);
        if p.shutdown && p.cancel && !p.queue.is_empty() {
            let cancelled = std::mem::take(&mut p.queue);
            drop(p);
            for job in cancelled {
                job(Some(ExecutorError::Cancelled))
            }
            shared.changed.notify_all();
            continue;
        }
        if p.shutdown && p.queue.is_empty() {
            p.idle.clear();
            shared.changed.notify_all();
            return;
        }
        if p.queue.is_empty() || (p.idle.is_empty() && p.workers >= shared.limit) {
            drop(shared.changed.wait(p).unwrap_or_else(|e| e.into_inner()));
            continue;
        }
        let Some(job) = p.queue.pop_front() else {
            continue;
        };
        p.active += 1;
        if let Some((_, tx)) = p.idle.pop() {
            if let Err(e) = tx.send(job) {
                p.active -= 1;
                p.queue.push_front(e.0)
            }
            continue;
        }
        p.serial += 1;
        let id = p.serial;
        p.workers += 1;
        drop(p);
        let worker = shared.clone();
        let (tx, rx) = mpsc::channel();
        match thread::Builder::new()
            .name(format!("{}_{id}", shared.prefix))
            .spawn(move || work(worker, id, rx))
        {
            Err(_) => {
                job(Some(ExecutorError::SpawnFailed));
                let mut p = lock(&shared.pool);
                p.active -= 1;
                p.workers -= 1;
                shared.changed.notify_all();
            }
            Ok(_) => {
                if let Err(e) = tx.send(job) {
                    (e.0)(Some(ExecutorError::SpawnFailed));
                }
            }
        }
    }
}
fn work(shared: Arc<Shared>, id: u64, first: mpsc::Receiver<Job>) {
    let Ok(mut job) = first.recv() else { return };
    loop {
        let cancel = lock(&shared.pool).cancel;
        let success = catch_unwind(AssertUnwindSafe(|| {
            job(cancel.then_some(ExecutorError::Cancelled))
        }))
        .is_ok();
        let reusable = success && reset_reused_thread_state();
        let (tx, rx) = mpsc::channel::<Job>();
        {
            let mut p = lock(&shared.pool);
            p.active -= 1;
            shared.changed.notify_all();
            if !reusable || p.shutdown && p.queue.is_empty() {
                p.workers -= 1;
                return;
            }
            p.idle.push((id, tx));
        }
        job = match rx.recv_timeout(shared.idle_timeout) {
            Ok(job) => job,
            Err(_) => {
                let mut p = lock(&shared.pool);
                if let Some(index) = p.idle.iter().position(|(key, _)| *key == id) {
                    p.idle.remove(index);
                } else if let Ok(assigned) = rx.try_recv() {
                    drop(p);
                    job = assigned;
                    continue;
                }
                p.workers -= 1;
                shared.changed.notify_all();
                return;
            }
        }
    }
}

pub const IDLE_TIMEOUT_S: f64 = 60.0;
