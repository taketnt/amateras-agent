//! Await synchronous persistence operations on the store's own executor.
//! A repository supplies a typed closure instead of dynamically looking up a
//! Python method. Verb errors remain in its return type, separate from I/O
//! errors submitting or receiving the work.
use super::answering::handed_over;
use std::future::poll_fn;
use std::io;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, Weak};
use std::task::{Poll, Waker};

pub type Job = Box<dyn FnOnce() + Send + 'static>;

pub trait Executor: Send + Sync {
    fn execute(&self, job: Job) -> io::Result<()>;
}

/// Standalone worker used for to_thread. Store calls use the supplied executor.
pub struct ThreadExecutor;
impl Executor for ThreadExecutor {
    fn execute(&self, job: Job) -> io::Result<()> {
        std::thread::Builder::new().spawn(job).map(|_| ())
    }
}

struct State<T> {
    result: Option<io::Result<std::thread::Result<T>>>,
    waker: Option<Waker>,
}

struct Completion<T>(Weak<Mutex<State<T>>>);

impl<T> Completion<T> {
    fn finish(&mut self, result: io::Result<std::thread::Result<T>>) {
        if let Some(state) = std::mem::take(&mut self.0).upgrade() {
            let wake = {
                let mut lock = state.lock().unwrap();
                lock.result = Some(result);
                lock.waker.take()
            };
            if let Some(waker) = wake {
                waker.wake();
            }
        }
    }
}

impl<T> Drop for Completion<T> {
    fn drop(&mut self) {
        if self.0.strong_count() == 0 {
            return;
        }
        self.finish(Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "executor dropped queued work",
        )));
    }
}

pub(super) async fn run_on<T: Send + 'static>(
    executor: &dyn Executor,
    call: impl FnOnce() -> T + Send + 'static,
) -> io::Result<T> {
    let state = Arc::new(Mutex::new(State {
        result: None,
        waker: None,
    }));
    let mut completion = Completion(Arc::downgrade(&state));
    let invoke = handed_over(call);
    executor.execute(Box::new(move || {
        // A request cancelled before the executor starts should not write.
        if completion.0.strong_count() != 0 {
            completion.finish(Ok(catch_unwind(AssertUnwindSafe(invoke))));
        }
    }))?;
    let result = poll_fn(|cx| {
        let mut lock = state.lock().unwrap();
        if let Some(result) = lock.result.take() {
            Poll::Ready(result)
        } else {
            lock.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    })
    .await?;
    match result {
        Ok(value) => Ok(value),
        Err(payload) => resume_unwind(payload),
    }
}

#[derive(Clone)]
pub struct AwaitableStore {
    executor: Arc<dyn Executor>,
}

impl AwaitableStore {
    pub fn new(executor: Arc<dyn Executor>) -> Self {
        Self { executor }
    }

    pub async fn call<T: Send + 'static>(
        &self,
        call: impl FnOnce() -> T + Send + 'static,
    ) -> io::Result<T> {
        run_on(self.executor.as_ref(), call).await
    }

    pub fn repository<R: Send + Sync + ?Sized + 'static>(
        &self,
        name: &str,
        repository: Arc<R>,
    ) -> io::Result<AwaitableRepository<R>> {
        check_public(name)?;
        Ok(AwaitableRepository {
            store: self.clone(),
            name: name.into(),
            repository,
        })
    }
}

fn check_public(name: &str) -> io::Result<()> {
    if name.is_empty() || name.starts_with('_') {
        Err(io::Error::new(io::ErrorKind::InvalidInput, name.to_owned()))
    } else {
        Ok(())
    }
}

pub struct AwaitableRepository<R: ?Sized> {
    store: AwaitableStore,
    name: String,
    repository: Arc<R>,
}

impl<R: Send + Sync + ?Sized + 'static> AwaitableRepository<R> {
    pub async fn call<T: Send + 'static>(
        &self,
        name: &str,
        verb: impl FnOnce(&R) -> T + Send + 'static,
    ) -> io::Result<T> {
        check_public(name)?;
        let refusal = match (self.name.as_str(), name) {
            ("messages", "read_snapshot") => Some("returns a context manager"),
            ("messages", "terminal_tool_call_payloads") => Some("streams its rows"),
            _ => None,
        };
        if let Some(reason) = refusal {
            return Err(io::Error::new(io::ErrorKind::InvalidInput,
                format!("{name} {reason} and has no awaitable form: run the plain verb off the event loop")));
        }
        let repository = self.repository.clone();
        self.store.call(move || verb(&repository)).await
    }

    /// For verbs that materialize a sequence via a lazy producer, collect while
    /// still running on the executor. Streaming protocols remain unavailable.
    pub async fn collect<I: IntoIterator>(
        &self,
        name: &str,
        verb: impl FnOnce(&R) -> I + Send + 'static,
    ) -> io::Result<Vec<I::Item>>
    where
        I::Item: Send + 'static,
    {
        self.call(name, move |repo| verb(repo).into_iter().collect())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::super::answering::{answers_client, client_waiting};
    use super::*;
    use std::future::Future;
    use std::task::{Context, Wake};

    struct WakeThread(std::thread::Thread);
    impl Wake for WakeThread {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    fn wait<F: Future>(work: F) -> F::Output {
        let waker = Waker::from(Arc::new(WakeThread(std::thread::current())));
        let mut work = std::pin::pin!(work);
        loop {
            match work.as_mut().poll(&mut Context::from_waker(&waker)) {
                Poll::Ready(value) => return value,
                Poll::Pending => std::thread::park(),
            }
        }
    }

    struct Queue(Mutex<Option<Job>>);
    impl Executor for Queue {
        fn execute(&self, job: Job) -> io::Result<()> {
            *self.0.lock().unwrap() = Some(job);
            Ok(())
        }
    }

    #[test]
    fn cancelled_queue_entry_never_runs_and_abandoned_work_reports_failure() {
        let queue = Arc::new(Queue(Mutex::new(None)));
        let store = AwaitableStore::new(queue.clone());
        let mut cx = Context::from_waker(Waker::noop());
        let (tx, rx) = std::sync::mpsc::channel();
        let mut cancelled = Box::pin(store.call(move || tx.send(())));
        assert!(cancelled.as_mut().poll(&mut cx).is_pending());
        drop(cancelled);
        queue.0.lock().unwrap().take().unwrap()();
        assert!(rx.try_recv().is_err());
        let mut abandoned = Box::pin(store.call(|| 1));
        assert!(abandoned.as_mut().poll(&mut cx).is_pending());
        drop(queue.0.lock().unwrap().take());
        assert_eq!(
            wait(abandoned).unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn repository_validates_verbs_and_collects_on_worker() {
        let store = AwaitableStore::new(Arc::new(ThreadExecutor));
        let repo = store.repository("messages", Arc::new(3usize)).unwrap();
        let here = std::thread::current().id();
        let values = wait(answers_client(repo.collect("list", move |n| {
            (0..*n).inspect(move |_| {
                assert_ne!(here, std::thread::current().id());
                assert!(client_waiting());
            })
        })))
        .unwrap();
        assert_eq!(values, vec![0, 1, 2]);
        for name in ["_private", "read_snapshot", "terminal_tool_call_payloads"] {
            assert_eq!(
                wait(repo.call(name, |_| ())).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
        assert!(!wait(store.call(client_waiting)).unwrap());
        assert_eq!(
            wait(store.call(|| Err::<(), _>("failure"))).unwrap(),
            Err("failure")
        );
    }

    #[test]
    #[should_panic(expected = "worker failed")]
    fn worker_panics_resume_on_the_caller() {
        let store = AwaitableStore::new(Arc::new(ThreadExecutor));
        let _ = wait(store.call(|| panic!("worker failed")));
    }
}
