//! In-process bounded dispatcher. Subscriber failures cannot stop the producer.
use super::events::MonitoringEvent;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{Arc, Condvar, Mutex, OnceLock},
    time::Duration,
};
pub const MAX_QUEUE: usize = 10000;
pub const DRAIN_BATCH: usize = 256;
pub type Subscriber = Arc<dyn Fn(&[MonitoringEvent]) + Send + Sync>;
#[derive(Default)]
struct State {
    enabled: bool,
    started: bool,
    closed: bool,
    queue: VecDeque<MonitoringEvent>,
    subscribers: Vec<Subscriber>,
    dropped: u64,
    dispatched: u64,
    dispatching: bool,
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}
#[derive(Default)]
pub struct MonitoringEmitter {
    shared: Arc<Shared>,
}
impl MonitoringEmitter {
    pub fn new(enabled: bool) -> Self {
        let emitter = Self::default();
        if let Ok(mut state) = emitter.shared.state.lock() {
            state.enabled = enabled;
        }
        emitter
    }
    pub fn subscribe(&self, callback: Subscriber) {
        if let Ok(mut s) = self.shared.state.lock() {
            if !s.closed && !s.subscribers.iter().any(|sub| Arc::ptr_eq(sub, &callback)) {
                s.subscribers.push(callback);
                s.enabled = true;
            }
        }
    }
    pub fn unsubscribe(&self, callback: &Subscriber) {
        if let Ok(mut s) = self.shared.state.lock() {
            s.subscribers.retain(|sub| !Arc::ptr_eq(sub, callback));
            s.enabled = !s.subscribers.is_empty();
        }
    }
    pub fn emit(&self, event: MonitoringEvent) {
        let Ok(mut s) = self.shared.state.lock() else {
            return;
        };
        if !s.enabled || s.closed {
            return;
        }
        if !s.started {
            let shared = self.shared.clone();
            if std::thread::Builder::new()
                .name("amateras-monitoring".into())
                .spawn(move || dispatch(shared))
                .is_err()
            {
                s.dropped += 1;
                return;
            }
            s.started = true;
        }
        if s.queue.len() == MAX_QUEUE {
            s.queue.pop_front();
            s.dropped += 1;
        }
        s.queue.push_back(event);
        self.shared.changed.notify_all();
    }
    pub fn stats(&self) -> Value {
        let Ok(s) = self.shared.state.lock() else {
            return Value::Null;
        };
        json!({"queued":s.queue.len(),"dropped":s.dropped,"dispatched":s.dispatched,"subscribers":s.subscribers.len()})
    }
    pub fn flush(&self, timeout: Duration) -> bool {
        let Ok(lock) = self.shared.state.lock() else {
            return false;
        };
        self.shared
            .changed
            .wait_timeout_while(lock, timeout, |s| !s.queue.is_empty() || s.dispatching)
            .is_ok_and(|(s, _)| s.queue.is_empty() && !s.dispatching)
    }
    pub fn close(&self) {
        if let Ok(mut s) = self.shared.state.lock() {
            s.closed = true;
            self.shared.changed.notify_all();
        }
    }
}
impl Drop for MonitoringEmitter {
    fn drop(&mut self) {
        self.close();
    }
}
fn dispatch(shared: Arc<Shared>) {
    loop {
        let Ok(mut s) = shared.state.lock() else {
            return;
        };
        while s.queue.is_empty() {
            if s.closed {
                return;
            }
            let Ok(next) = shared.changed.wait(s) else {
                return;
            };
            s = next;
        }
        let n = s.queue.len().min(DRAIN_BATCH);
        let batch: Vec<_> = s.queue.drain(..n).collect();
        s.dispatching = true;
        let callbacks = s.subscribers.clone();
        drop(s);
        for callback in callbacks {
            let _ = catch_unwind(AssertUnwindSafe(|| callback(&batch)));
        }
        let Ok(mut s) = shared.state.lock() else {
            return;
        };
        s.dispatching = false;
        s.dispatched += n as u64;
        shared.changed.notify_all();
    }
}
pub fn get_emitter() -> &'static MonitoringEmitter {
    static INSTANCE: OnceLock<MonitoringEmitter> = OnceLock::new();
    INSTANCE.get_or_init(MonitoringEmitter::default)
}
pub fn emit(event: MonitoringEvent) {
    get_emitter().emit(event);
}
