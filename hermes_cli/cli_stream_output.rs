//! Reentrant worker output gate with nonblocking interrupt settlement.
use std::collections::{HashSet, VecDeque};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::{self, ThreadId};

pub type Paint = Box<dyn FnOnce() + Send + 'static>;

#[derive(Default)]
struct State {
    holder: Option<ThreadId>,
    sealed: HashSet<ThreadId>,
    owed: VecDeque<Paint>,
    behind: VecDeque<Paint>,
    ordering: bool,
}

#[derive(Default)]
struct Gate {
    state: Mutex<State>,
    available: Condvar,
}

static ORDERING: Mutex<Vec<Weak<Gate>>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Default)]
pub struct StreamOutput(Arc<Gate>);

impl StreamOutput {
    pub fn worker_output<T>(&self, paint: impl FnOnce() -> T) -> Option<T> {
        let id = thread::current().id();
        let mut state = lock(&self.0.state);
        loop {
            if state.holder == Some(id) {
                drop(state);
                return Some(paint());
            }
            if state.sealed.contains(&id) {
                return None;
            }
            if state.holder.is_none() {
                break;
            }
            state = self
                .0
                .available
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
        state.holder = Some(id);
        drop(state);
        let result = catch_unwind(AssertUnwindSafe(paint));
        self.release();
        match result {
            Ok(value) => Some(value),
            Err(panic) => resume_unwind(panic),
        }
    }

    pub fn seal_worker(&self, worker: ThreadId, flush: impl FnOnce() + Send + 'static) {
        let mut state = lock(&self.0.state);
        if !state.sealed.insert(worker) {
            return;
        }
        state.owed.push_back(Box::new(flush));
        if state.holder.is_some() {
            if !state.ordering {
                state.ordering = true;
                lock(&ORDERING).push(Arc::downgrade(&self.0));
            }
            return;
        }
        state.holder = Some(thread::current().id());
        drop(state);
        self.release();
    }

    /// Once the owner has joined a worker its ID no longer needs a seal.
    pub fn forget_joined_worker(&self, worker: ThreadId) {
        lock(&self.0.state).sealed.remove(&worker);
    }

    pub fn defer(&self, paint: Paint) -> Result<(), Paint> {
        let mut state = lock(&self.0.state);
        if !state.ordering || state.holder == Some(thread::current().id()) {
            return Err(paint);
        }
        state.behind.push_back(paint);
        Ok(())
    }

    fn release(&self) {
        let mut panic = None;
        loop {
            let mut state = lock(&self.0.state);
            let task = state.owed.pop_front().or_else(|| state.behind.pop_front());
            let Some(task) = task else {
                if state.ordering {
                    state.ordering = false;
                    lock(&ORDERING).retain(|w| !std::ptr::eq(w.as_ptr(), Arc::as_ptr(&self.0)));
                }
                state.holder = None;
                self.0.available.notify_all();
                break;
            };
            drop(state);
            if let Err(err) = catch_unwind(AssertUnwindSafe(task)) {
                panic = Some(err);
            }
        }
        if let Some(err) = panic {
            resume_unwind(err);
        }
    }
}

/// Returns the callback to its caller when no outstanding footer blocks it.
pub fn defer_paint(mut paint: Paint) -> Result<(), Paint> {
    let waiting = lock(&ORDERING).clone();
    for gate in waiting.iter().filter_map(Weak::upgrade) {
        paint = match StreamOutput(gate).defer(paint) {
            Ok(()) => return Ok(()),
            Err(paint) => paint,
        };
    }
    Err(paint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn settling_preserves_nested_output_and_queues_behind_footer() {
        let output = StreamOutput::default();
        let worker = output.clone();
        let (start, ready) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        let (tx, log) = mpsc::channel();
        let inner = tx.clone();
        let handle = thread::spawn(move || {
            worker.worker_output(|| {
                start.send(()).unwrap();
                wait.recv().unwrap();
                worker.worker_output(|| inner.send(1).unwrap());
            });
            assert!(worker.worker_output(|| 42).is_none());
        });
        ready.recv().unwrap();
        let footer = tx.clone();
        output.seal_worker(handle.thread().id(), move || footer.send(2).unwrap());
        assert!(output.defer(Box::new(move || tx.send(3).unwrap())).is_ok());
        go.send(()).unwrap();
        handle.join().unwrap();
        assert_eq!(log.try_iter().collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(output.worker_output(|| 42), Some(42));
    }

    #[test]
    fn panic_releases_gate() {
        let output = StreamOutput::default();
        let result = catch_unwind(AssertUnwindSafe(|| {
            output.worker_output(|| panic!("paint"))
        }));
        assert!(result.is_err());
        assert_eq!(output.worker_output(|| 1), Some(1));
    }
}
