use std::process::Child;
use std::thread::{self, JoinHandle};

pub fn close_late_session_db_result<T: Send + 'static>(worker: JoinHandle<T>) -> JoinHandle<()> {
    thread::spawn(move || drop(worker.join()))
}

/// On a synchronous return the caller still owns the worker and both callbacks.
pub fn defer_teardown_to_running_worker<T, F, G>(
    worker: &mut Option<JoinHandle<T>>,
    finalize: &mut Option<F>,
    teardown: &mut Option<G>,
) -> bool
where
    T: Send + 'static,
    F: FnOnce() + Send + 'static,
    G: FnOnce() + Send + 'static,
{
    if worker.as_ref().is_none_or(JoinHandle::is_finished) {
        return false;
    }
    let running = worker.take().unwrap();
    let finish = finalize.take();
    let cleanup = teardown.take();
    thread::spawn(move || {
        let _ = running.join();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(f) = finish {
                f();
            }
        }));
        if let Some(f) = cleanup {
            f();
        }
        if let Err(payload) = result {
            std::panic::resume_unwind(payload);
        }
    });
    true
}

pub fn reap_terminal_worker_in_background(
    mut child: Child,
) -> JoinHandle<std::io::Result<std::process::ExitStatus>> {
    thread::spawn(move || child.wait())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    #[test]
    fn defer_until_exit() {
        let (release, wait) = channel();
        let mut worker = Some(thread::spawn(move || wait.recv().unwrap()));
        let (tx, rx) = channel();
        let done = tx.clone();
        assert!(defer_teardown_to_running_worker(
            &mut worker,
            &mut Some(move || tx.send(1).unwrap()),
            &mut Some(move || done.send(2).unwrap())
        ));
        assert!(rx.try_recv().is_err());
        release.send(()).unwrap();
        assert_eq!(rx.into_iter().collect::<Vec<_>>(), vec![1, 2]);
    }
}
