//! One shared timer. Callbacks run independently and cannot overlap their own previous invocation.
use std::{
    collections::BTreeMap,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{mpsc, Arc, Condvar, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};
type Callback = Arc<dyn Fn() -> bool + Send + Sync>;
struct State {
    callback: Option<Callback>,
    runner: Option<thread::ThreadId>,
}
struct Job {
    interval: Duration,
    state: Mutex<State>,
    idle: Condvar,
}
enum Message {
    Queue(Instant, Arc<Job>),
    Wake,
    Shutdown,
}
#[derive(Clone)]
pub struct ScheduledHandle {
    job: Arc<Job>,
    sender: mpsc::Sender<Message>,
}
impl ScheduledHandle {
    pub fn cancelled(&self) -> bool {
        self.job.state.lock().map_or(true, |s| s.callback.is_none())
    }
    pub fn cancel(&self, wait: Option<Duration>) {
        let mut state = self.job.state.lock().unwrap_or_else(|e| e.into_inner());
        let callback = state.callback.take();
        let _ = self.sender.send(Message::Wake);
        if let Some(timeout) = wait.filter(|_| state.runner != Some(thread::current().id())) {
            let _wait = self
                .job
                .idle
                .wait_timeout_while(state, timeout, |s| s.runner.is_some());
            drop(_wait);
        } else {
            drop(state)
        }
        drop(callback);
    }
}
fn finish(job: Arc<Job>, sender: &mpsc::Sender<Message>, again: bool) {
    let mut state = job.state.lock().unwrap_or_else(|e| e.into_inner());
    state.runner = None;
    job.idle.notify_all();
    if again && state.callback.is_some() {
        if let Some(due) = Instant::now().checked_add(job.interval) {
            if sender.send(Message::Queue(due, job.clone())).is_ok() {
                return;
            }
        }
    }
    let retired = state.callback.take();
    drop(state);
    drop(retired);
}
fn dispatch(job: Arc<Job>, sender: &mpsc::Sender<Message>) {
    let state = job.state.lock().unwrap_or_else(|e| e.into_inner());
    let Some(callback) = state.callback.clone() else {
        return;
    };
    let worker = job.clone();
    let tx = sender.clone();
    let result = thread::Builder::new()
        .name("amateras-periodic-callback".into())
        .spawn(move || {
            let mut state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.callback.is_none() {
                return;
            }
            state.runner = Some(thread::current().id());
            drop(state);
            let again = catch_unwind(AssertUnwindSafe(|| callback())).unwrap_or(true);
            finish(worker, &tx, again);
        });
    drop(state);
    if result.is_err() {
        finish(job, sender, true)
    }
}
fn run(receiver: mpsc::Receiver<Message>, sender: mpsc::Sender<Message>) {
    let mut queue = BTreeMap::<(Instant, u64), Arc<Job>>::new();
    let mut seq = 0u64;
    loop {
        let msg = if let Some((&(when, _), job)) = queue.first_key_value() {
            if job.state.lock().map_or(true, |s| s.callback.is_none()) {
                queue.pop_first();
                continue;
            }
            match receiver.recv_timeout(when.saturating_duration_since(Instant::now())) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some((_, job)) = queue.pop_first() {
                        dispatch(job, &sender)
                    }
                    continue;
                }
                Err(_) => break,
            }
        } else {
            match receiver.recv() {
                Ok(m) => m,
                Err(_) => break,
            }
        };
        match msg {
            Message::Queue(due, job) => {
                seq = seq.wrapping_add(1);
                queue.insert((due, seq), job);
            }
            Message::Wake => {
                queue.retain(|_, job| job.state.lock().is_ok_and(|s| s.callback.is_some()))
            }
            Message::Shutdown => break,
        }
    }
    drop(receiver);
    for job in queue.into_values() {
        finish(job, &sender, false)
    }
}
pub struct PeriodicScheduler {
    sender: mpsc::Sender<Message>,
}
impl PeriodicScheduler {
    pub fn new() -> Result<Self, &'static str> {
        let (sender, rx) = mpsc::channel();
        let tx = sender.clone();
        thread::Builder::new()
            .name("amateras-periodic-scheduler".into())
            .spawn(move || run(rx, tx))
            .map_err(|_| "timer unavailable")?;
        Ok(Self { sender })
    }
    /// Only explicitly supplied maintenance callbacks may be scheduled.
    pub fn schedule(
        &self,
        interval: Duration,
        callback: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<ScheduledHandle, &'static str> {
        if interval.is_zero() {
            return Err("invalid interval");
        }
        let due = Instant::now()
            .checked_add(interval)
            .ok_or("invalid interval")?;
        let job = Arc::new(Job {
            interval,
            state: Mutex::new(State {
                callback: Some(Arc::new(callback)),
                runner: None,
            }),
            idle: Condvar::new(),
        });
        self.sender
            .send(Message::Queue(due, job.clone()))
            .map_err(|_| "timer closed")?;
        Ok(ScheduledHandle {
            job,
            sender: self.sender.clone(),
        })
    }
}
impl Drop for PeriodicScheduler {
    fn drop(&mut self) {
        let _ = self.sender.send(Message::Shutdown);
    }
}
pub fn schedule(
    interval: Duration,
    callback: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<ScheduledHandle, &'static str> {
    static SHARED: OnceLock<Mutex<Option<PeriodicScheduler>>> = OnceLock::new();
    let mut scheduler = SHARED
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| "timer unavailable")?;
    if scheduler.is_none() {
        *scheduler = Some(PeriodicScheduler::new()?)
    }
    scheduler
        .as_ref()
        .ok_or("timer unavailable")?
        .schedule(interval, callback)
}
#[test]
fn cancellation() {
    let sched = PeriodicScheduler::new().unwrap();
    assert!(sched.schedule(Duration::ZERO, || true).is_err());
    let h = sched
        .schedule(Duration::from_secs(300), || panic!())
        .unwrap();
    h.cancel(None);
    assert!(h.cancelled());
}
