//! Detached workers for best-effort tasks. Durable writes belong on a foreground worker.
use std::{
    collections::BTreeSet,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
type Task = Box<dyn FnOnce() + Send + 'static>;
type Active = Arc<Mutex<BTreeSet<(String, String)>>>;
struct Reservation(Active, (String, String));
impl Drop for Reservation {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.1);
    }
}
pub struct DaemonThreadPoolExecutor {
    sender: Option<mpsc::Sender<Task>>,
    workers: Vec<thread::JoinHandle<()>>,
    active: Active,
}
impl DaemonThreadPoolExecutor {
    pub fn new(max_workers: usize) -> Result<Self, &'static str> {
        if max_workers == 0 {
            return Err("empty worker pool");
        }
        let (sender, receiver) = mpsc::channel::<Task>();
        let receiver = Arc::new(Mutex::new(receiver));
        let mut workers = Vec::new();
        for n in 0..max_workers {
            let rx = receiver.clone();
            let thread = thread::Builder::new()
                .name(format!("amateras-daemon-{n}"))
                .spawn(move || loop {
                    let job = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(job) = job else { break };
                    let _ = catch_unwind(AssertUnwindSafe(job));
                })
                .map_err(|_| "worker spawn failed")?;
            workers.push(thread);
        }
        Ok(Self {
            sender: Some(sender),
            workers,
            active: Default::default(),
        })
    }
    /// The verifier runs at admission and again on the worker immediately before the action.
    pub fn submit<T: Send + 'static>(
        &self,
        profile: &str,
        id: &str,
        verify: impl Fn(&str, &str) -> bool + Send + 'static,
        work: impl FnOnce(&str) -> T + Send + 'static,
    ) -> Result<mpsc::Receiver<Result<T, &'static str>>, &'static str> {
        let sender = self.sender.as_ref().ok_or("pool closed")?;
        if profile.trim().is_empty() || id.trim().is_empty() || !verify(profile, id) {
            return Err("unapproved worker");
        }
        let key = (profile.into(), id.into());
        if !self
            .active
            .lock()
            .map_err(|_| "worker inventory unavailable")?
            .insert(key.clone())
        {
            return Err("duplicate worker");
        }
        let guard = Reservation(self.active.clone(), key);
        let (reply, result) = mpsc::channel();
        sender
            .send(Box::new(move || {
                let (scope, name) = &guard.1;
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    if verify(scope, name) {
                        Ok(work(scope))
                    } else {
                        Err("approval expired")
                    }
                }))
                .unwrap_or(Err("worker panicked"));
                drop(guard);
                let _ = reply.send(outcome);
            }))
            .map_err(|_| "pool closed")?;
        Ok(result)
    }
    /// Closing the queue prevents new admissions. Drop never joins an unresponsive worker.
    pub fn shutdown(&mut self, wait: Duration) -> bool {
        self.sender.take();
        let start = Instant::now();
        loop {
            self.workers.retain(|w| !w.is_finished());
            if self.workers.is_empty() {
                return true;
            }
            if start.elapsed() >= wait
                || self
                    .workers
                    .iter()
                    .any(|w| w.thread().id() == thread::current().id())
            {
                return false;
            }
            thread::sleep(
                wait.saturating_sub(start.elapsed())
                    .min(Duration::from_millis(2)),
            );
        }
    }
}
#[test]
fn duplicate_is_refused() {
    let mut pool = DaemonThreadPoolExecutor::new(1).unwrap();
    let (tx, rx) = mpsc::channel();
    let first = pool
        .submit("profile", "task", |_, _| true, move |_| rx.recv().unwrap())
        .unwrap();
    assert!(pool.submit("profile", "task", |_, _| true, |_| ()).is_err());
    tx.send(5).unwrap();
    assert_eq!(first.recv_timeout(Duration::from_secs(3)).unwrap(), Ok(5));
    assert!(pool.shutdown(Duration::from_secs(3)));
}
