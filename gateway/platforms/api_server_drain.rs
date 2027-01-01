//! Admitted work owns a guard until it is actually finished, including after cancellation.
use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
pub const STORE_CLOSE_WAIT_S: u64 = 2;
#[derive(Default)]
struct State {
    active: usize,
    draining: bool,
    closed: bool,
    closing: bool,
}
#[derive(Default, Clone)]
pub struct DrainGate {
    shared: Arc<(Mutex<State>, Condvar)>,
}
pub struct WorkGuard {
    gate: DrainGate,
}
impl Drop for WorkGuard {
    fn drop(&mut self) {
        let (state, signal) = self.gate.shared.as_ref();
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        state.active -= 1;
        if state.active == 0 {
            signal.notify_all()
        }
    }
}
impl DrainGate {
    pub fn acquire(&self) -> Result<WorkGuard, &'static str> {
        let mut state = self.shared.0.lock().map_err(|_| "storage_unavailable")?;
        if state.draining || state.closed {
            return Err("runtime_draining");
        }
        state.active = state.active.checked_add(1).ok_or("runtime_draining")?;
        Ok(WorkGuard { gate: self.clone() })
    }
    pub fn live_count(&self) -> usize {
        self.shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
    }
    pub fn begin_drain(&self) {
        self.shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .draining = true
    }
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let (state, signal) = self.shared.as_ref();
        let start = Instant::now();
        let Ok(mut state) = state.lock() else {
            return false;
        };
        while state.active > 0 {
            let Some(left) = timeout.checked_sub(start.elapsed()) else {
                return false;
            };
            let Ok((guard, wait)) = signal.wait_timeout(state, left) else {
                return false;
            };
            state = guard;
            if wait.timed_out() && state.active != 0 {
                return false;
            }
        }
        true
    }
    /// False leaves the store open and gated. A later invocation can finish teardown.
    pub fn close_stores_after_drain(&self, timeout: Duration, close: impl FnOnce()) -> bool {
        self.begin_drain();
        if !self.wait_idle(timeout) {
            return false;
        }
        let Ok(mut state) = self.shared.0.lock() else {
            return false;
        };
        if state.closed {
            return true;
        }
        if state.closing {
            return false;
        }
        state.closing = true;
        drop(state);
        close();
        let mut state = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        true
    }
}

crate::native::inputs::required! {
    State {
        abandoned,
        ran,
    }
}

crate::native::inputs::assign! {
    State {
        set_abandoned ["abandoned"] => true,
        set_ran ["ran"] => true,
    }
}
