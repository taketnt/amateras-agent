//! Only a request's own execution and its explicitly awaited work may use
//! committed totals. Enter the scope on every poll, never across suspension.
use std::cell::RefCell;
use std::future::{poll_fn, Future};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

type Request = Arc<AtomicBool>;
thread_local! {
    static CURRENT: RefCell<Option<Request>> = const { RefCell::new(None) };
}

fn current() -> Option<Request> {
    CURRENT.with_borrow(|slot| slot.as_ref().filter(|r| r.load(Ordering::Acquire)).cloned())
}

pub fn client_waiting() -> bool {
    current().is_some()
}

struct Owner(Request);
impl Drop for Owner {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct Restore(Option<Request>);
impl Drop for Restore {
    fn drop(&mut self) {
        CURRENT.replace(self.0.take());
    }
}

fn scoped<T>(request: Option<Request>, call: impl FnOnce() -> T) -> T {
    let _restore = Restore(CURRENT.replace(request));
    call()
}

/// Synchronous scope. Use answers_client for code that can suspend.
pub fn answering_client<T>(call: impl FnOnce() -> T) -> T {
    let owner = Owner(Arc::new(AtomicBool::new(true)));
    scoped(Some(owner.0.clone()), call)
}

async fn scoped_future<F: Future>(request: Option<Request>, work: F) -> F::Output {
    let mut work = pin!(work);
    poll_fn(|cx| scoped(request.clone(), || work.as_mut().poll(cx))).await
}

/// Dropping this future invalidates handovers, including already running workers.
pub async fn answers_client<F: Future>(work: F) -> F::Output {
    let owner = Owner(Arc::new(AtomicBool::new(true)));
    scoped_future(Some(owner.0.clone()), work).await
}

/// Capture the request when the task is created, not at its first poll.
pub fn awaited_task<F: Future>(work: F) -> impl Future<Output = F::Output> {
    scoped_future(current(), work)
}

pub fn handed_over<T>(call: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let request = current();
    move || scoped(request, call)
}

pub async fn to_thread<T: Send + 'static>(
    call: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<T> {
    super::aio::run_on(&super::aio::ThreadExecutor, call).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Context, Poll, Waker};

    #[test]
    fn nested_requests_restore_after_unwind_and_expire_independently() {
        assert!(!client_waiting());
        answering_client(|| {
            assert!(client_waiting());
            assert!(!std::thread::spawn(client_waiting).join().unwrap());
            assert!(std::thread::spawn(handed_over(client_waiting))
                .join()
                .unwrap());
            let expired = answering_client(|| handed_over(client_waiting));
            assert!(!expired());
            let _ = std::panic::catch_unwind(|| answering_client(|| panic!("cancel")));
            assert!(client_waiting());
        });
        assert!(!client_waiting());
    }

    #[test]
    fn task_scope_is_poll_local_and_revoked_on_drop() {
        let mut cx = Context::from_waker(Waker::noop());
        let mut child = None;
        let mut owner = Box::pin(answers_client(async {
            child = Some(Box::pin(awaited_task(async { client_waiting() })));
            assert!(client_waiting());
            assert!(awaited_task(async { client_waiting() }).await);
            std::future::pending::<()>().await;
        }));
        assert!(owner.as_mut().poll(&mut cx).is_pending());
        assert!(!client_waiting());
        drop(owner);
        assert_eq!(child.unwrap().as_mut().poll(&mut cx), Poll::Ready(false));
    }

    #[test]
    fn cancellation_revokes_work_already_running_on_another_thread() {
        let (started, rx) = std::sync::mpsc::channel();
        let (resume, pause) = std::sync::mpsc::channel();
        let (done, result) = std::sync::mpsc::channel();
        let mut request = Box::pin(answers_client(to_thread(move || {
            started.send(client_waiting()).unwrap();
            pause.recv().unwrap();
            done.send(client_waiting()).unwrap();
        })));
        assert!(request
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending());
        assert!(rx.recv().unwrap());
        drop(request);
        resume.send(()).unwrap();
        assert!(!result.recv().unwrap());
    }
}
