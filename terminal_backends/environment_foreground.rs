//! Fence concurrent foreground launches against exit or graceful cleanup.
use super::streams::{ProcessHandle, TerminalResult};
use std::{
    collections::BTreeMap,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
#[derive(Default)]
struct State {
    fenced: bool,
    epoch: u64,
    next: u64,
    pending: usize,
    live: BTreeMap<u64, Arc<dyn ProcessHandle>>,
}
#[derive(Default)]
pub struct Foreground {
    state: Mutex<State>,
    ready: Condvar,
}
pub(crate) struct Launch<'a> {
    registry: &'a Foreground,
    epoch: u64,
    id: u64,
}
pub(crate) struct Running<'a> {
    registry: &'a Foreground,
    id: u64,
    finished: bool,
}
impl Foreground {
    pub(crate) fn enter(&self) -> TerminalResult<Launch<'_>> {
        let mut s = self
            .state
            .lock()
            .map_err(|_| "foreground registry unavailable")?;
        if s.fenced {
            return Err("terminal shutting down");
        }
        s.next = s
            .next
            .checked_add(1)
            .ok_or("launch identifiers exhausted")?;
        s.pending += 1;
        Ok(Launch {
            registry: self,
            epoch: s.epoch,
            id: s.next,
        })
    }
    pub fn kill_live_foreground_processes(&self, force: bool) -> usize {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.fenced |= force || state.epoch == u64::MAX;
        state.epoch = state.epoch.saturating_add(1);
        let live = std::mem::take(&mut state.live);
        drop(state);
        for child in live.values() {
            child.terminate(force);
        }
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let _wait = self
            .ready
            .wait_timeout_while(state, Duration::from_millis(500), |s| s.pending != 0);
        live.len()
    }
}
impl<'a> Launch<'a> {
    pub(crate) fn register(self, child: Arc<dyn ProcessHandle>) -> TerminalResult<Running<'a>> {
        let mut s = self
            .registry
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if s.fenced || s.epoch != self.epoch {
            let force = s.fenced;
            drop(s);
            child.terminate(force);
            return Err("launch cancelled by cleanup");
        }
        s.live.insert(self.id, child);
        drop(s);
        Ok(Running {
            registry: self.registry,
            id: self.id,
            finished: false,
        })
    }
}
impl Drop for Launch<'_> {
    fn drop(&mut self) {
        let mut s = self
            .registry
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        s.pending = s.pending.saturating_sub(1);
        self.registry.ready.notify_all();
    }
}
impl Running<'_> {
    pub(crate) fn finish(&mut self) -> bool {
        let child = self
            .registry
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .live
            .remove(&self.id);
        self.finished = true;
        child.is_some()
    }
    pub(crate) fn cancelled(&self) -> bool {
        !self
            .registry
            .state
            .lock()
            .is_ok_and(|s| s.live.contains_key(&self.id))
    }
}
impl Drop for Running<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let child = self
                .registry
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .live
                .remove(&self.id);
            if let Some(child) = child {
                child.terminate(true);
            }
        }
    }
}

pub const GRACEFUL_SPAWN_WAIT_S: f64 = 0.5;
pub const HARD_KILL_BUDGET_S: f64 = 0.5;
