//! Shutdown and startup share one cancellation source.
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{Condvar, Mutex},
    time::Duration,
};
pub fn csv_or_list_to_set(raw: &Value) -> HashSet<String> {
    let text = |v: &Value| {
        v.as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| v.to_string())
    };
    let values: Vec<_> = match raw {
        Value::Null => return HashSet::new(),
        Value::Array(a) => a.iter().map(text).collect(),
        _ => text(raw).split(',').map(str::to_owned).collect(),
    };
    values
        .into_iter()
        .map(|v| v.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}
#[derive(Clone, Copy, Default)]
pub struct ShutdownState {
    pub stop_task: bool,
    pub restart: bool,
    pub detached: bool,
    pub service: bool,
    pub draining: bool,
    pub signal: bool,
    pub takeover: bool,
    pub shutdown: bool,
}
impl ShutdownState {
    pub fn startup_should_abort(self) -> bool {
        self.stop_task
            || self.restart
            || self.draining
            || self.signal
            || self.takeover
            || self.shutdown
    }
    pub fn abort_startup_if_shutdown_requested(
        self,
        check: bool,
        current_is_stop_task: bool,
        wait: impl FnOnce(),
        stop: impl FnOnce(bool, bool, bool),
    ) -> bool {
        if check && !self.startup_should_abort() {
            return false;
        }
        if self.stop_task && !current_is_stop_task {
            wait()
        } else if !self.shutdown {
            stop(self.restart, self.detached, self.service)
        }
        true
    }
}
#[derive(Default)]
pub struct WatcherNaps {
    generation: Mutex<u64>,
    wake: Condvar,
}
impl WatcherNaps {
    pub fn interruptible_sleep(&self, duration: Duration, running: impl Fn() -> bool) {
        let guard = self.generation.lock().unwrap_or_else(|e| e.into_inner());
        let generation = *guard;
        drop(
            self.wake
                .wait_timeout_while(guard, duration, |g| *g == generation && running()),
        );
    }
    pub fn wake_sleeping_watchers(&self) {
        let mut g = self.generation.lock().unwrap_or_else(|e| e.into_inner());
        *g = g.wrapping_add(1);
        self.wake.notify_all();
    }
}
