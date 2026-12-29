//! Dispatch-scoped notification leases. Dropping the owner wakes any pending receivers.
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, Weak};
type Notify = Arc<dyn Fn(&Value) -> Result<(), &'static str> + Send + Sync>;
type Cancel = Box<dyn FnOnce() + Send>;
struct State {
    active: bool,
    callback: Option<Notify>,
    cancel: Vec<Cancel>,
}
struct Inner {
    key: String,
    state: Mutex<State>,
}
impl Inner {
    fn release(&self) {
        let (callback, cancel) = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            s.active = false;
            (s.callback.take(), std::mem::take(&mut s.cancel))
        };
        drop(callback);
        for f in cancel {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        }
    }
}
#[derive(Default)]
pub struct Registry {
    leases: Mutex<Vec<Weak<Inner>>>,
}
pub struct NotifyLease(Arc<Inner>);
impl Registry {
    pub fn acquire(&self, key: &str, callback: Option<Notify>) -> NotifyLease {
        let inner = Arc::new(Inner {
            key: key.into(),
            state: Mutex::new(State {
                active: !key.trim().is_empty(),
                callback,
                cancel: Vec::new(),
            }),
        });
        let mut leases = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        leases.retain(|w| w.strong_count() > 0);
        leases.push(Arc::downgrade(&inner));
        NotifyLease(inner)
    }
    pub fn revoke_session(&self, key: &str) {
        let mut revoke = Vec::new();
        self.leases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|w| {
                let Some(inner) = w.upgrade() else {
                    return false;
                };
                if inner.key == key {
                    revoke.push(inner);
                    false
                } else {
                    true
                }
            });
        for inner in revoke {
            inner.release();
        }
    }
}
impl NotifyLease {
    pub fn session_key(&self) -> &str {
        &self.0.key
    }
    pub fn deliverable(&self) -> bool {
        self.0
            .state
            .lock()
            .is_ok_and(|s| s.active && s.callback.is_some())
    }
    pub fn on_cancel(&self, f: impl FnOnce() + Send + 'static) {
        if let Ok(mut s) = self.0.state.lock() {
            if s.active {
                s.cancel.push(Box::new(f));
                return;
            }
        }
        f();
    }
    pub fn notify(&self, data: &Value) -> Result<(), &'static str> {
        let cb = {
            let state = self.0.state.lock().map_err(|_| "approval unavailable")?;
            if !state.active {
                return Err("background task ended");
            }
            state
                .callback
                .clone()
                .ok_or("approval channel unavailable")?
        };
        cb(data)
    }
    pub fn stranded_denial(&self, gateway: bool, noun: &str, pattern: &str) -> Option<Value> {
        (gateway && !self.deliverable()).then(||json!({"approved":false,"outcome":"notify_failed","noun":noun,"pattern_key":pattern,"message":"No approval channel available. Start an interactive turn."}))
    }
    pub fn release(&self) {
        self.0.release();
    }
    pub fn run<T>(self, op: impl FnOnce(&Self) -> T) -> T {
        op(&self)
    }
}
impl Drop for NotifyLease {
    fn drop(&mut self) {
        self.release();
    }
}
