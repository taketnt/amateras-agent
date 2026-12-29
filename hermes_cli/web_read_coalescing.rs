//! One in-flight read per home and bound argument set. One instance per route/event loop.
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    io,
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll, Waker},
    thread,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

type Key = (PathBuf, String);
type Task<T> = Box<dyn FnOnce() -> T + Send>;
type Answer<T> = Result<Arc<T>, &'static str>;

struct Pending<T> {
    answer: Option<Answer<T>>,
    waiters: Vec<Waker>,
}

pub struct ReadTicket<T>(Arc<Mutex<Pending<T>>>);

impl<T> Future for ReadTicket<T> {
    type Output = Answer<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut pending = lock(&self.0);
        if let Some(result) = &pending.answer {
            return Poll::Ready(result.clone());
        }
        if !pending.waiters.iter().any(|w| w.will_wake(cx.waker())) {
            pending.waiters.push(cx.waker().clone());
        }
        Poll::Pending
    }
}

struct Queue<T> {
    calls: HashMap<Key, Arc<Mutex<Pending<T>>>>,
    work: VecDeque<(Key, Task<T>)>,
    running: bool,
}

pub struct CoalescedRead<T> {
    queue: Arc<Mutex<Queue<T>>>,
}

impl<T> Default for CoalescedRead<T> {
    fn default() -> Self {
        Self {
            queue: Arc::new(Mutex::new(Queue {
                calls: HashMap::new(),
                work: VecDeque::new(),
                running: false,
            })),
        }
    }
}

impl<T: Send + Sync + 'static> CoalescedRead<T> {
    /// Bind defaults and identity-sensitive parameters before calling. The worker
    /// receives the captured profile path rather than consulting a thread-local home.
    pub fn coalesced_read(
        &self,
        home: &Path,
        bound: &Value,
        read: impl FnOnce(&Path, &Value) -> T + Send + 'static,
    ) -> io::Result<ReadTicket<T>> {
        let key = (home.to_owned(), bound.to_string());
        let mut queue = lock(&self.queue);
        if let Some(call) = queue.calls.get(&key) {
            return Ok(ReadTicket(call.clone()));
        }
        if !queue.running {
            let state = self.queue.clone();
            thread::Builder::new()
                .name("web-read".into())
                .spawn(move || Self::drain(state))?;
            queue.running = true;
        }
        let pending = Arc::new(Mutex::new(Pending {
            answer: None,
            waiters: Vec::new(),
        }));
        queue.calls.insert(key.clone(), pending.clone());
        let home = home.to_owned();
        let bound = bound.clone();
        queue
            .work
            .push_back((key, Box::new(move || read(&home, &bound))));
        Ok(ReadTicket(pending))
    }

    fn drain(state: Arc<Mutex<Queue<T>>>) {
        loop {
            let (key, task) = {
                let mut queue = lock(&state);
                let Some(next) = queue.work.pop_front() else {
                    queue.running = false;
                    return;
                };
                next
            };
            let answer = catch_unwind(AssertUnwindSafe(task))
                .map(Arc::new)
                .map_err(|_| "read worker failed");
            let pending = lock(&state).calls.remove(&key).expect("registered read");
            let waiters = {
                let mut pending = lock(&pending);
                pending.answer = Some(answer);
                std::mem::take(&mut pending.waiters)
            };
            for waiter in waiters {
                let _ = catch_unwind(AssertUnwindSafe(|| waiter.wake()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::mpsc;

    #[test]
    fn dropping_a_caller_does_not_release_admission_or_share_across_profiles() {
        let reads = CoalescedRead::<u32>::default();
        let (release, hold) = mpsc::channel();
        let (done, completion) = mpsc::channel();
        let first = reads
            .coalesced_read(Path::new("a"), &json!({"x":1,"y":2}), move |_, _| {
                hold.recv().unwrap();
                1
            })
            .unwrap();
        let same = reads
            .coalesced_read(Path::new("a"), &json!({"y":2,"x":1}), |_, _| panic!())
            .unwrap();
        assert!(Arc::ptr_eq(&first.0, &same.0));
        drop(first);
        let other = reads
            .coalesced_read(Path::new("b"), &json!({"x":1,"y":2}), move |_, _| {
                done.send(()).unwrap();
                2
            })
            .unwrap();
        assert!(!Arc::ptr_eq(&same.0, &other.0));
        assert!(completion.try_recv().is_err());
        release.send(()).unwrap();
        completion
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        let result = lock(&same.0).answer.clone().unwrap().unwrap();
        assert_eq!(*result, 1);
        let fresh = reads
            .coalesced_read(Path::new("a"), &json!({"x":1,"y":2}), |_, _| 3)
            .unwrap();
        assert!(!Arc::ptr_eq(&same.0, &fresh.0));
    }
}
