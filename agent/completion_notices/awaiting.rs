//! Completion ownership remains visible while an event is being routed.
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

#[derive(Default)]
pub struct ProcessState {
    pub owner_task_id: String,
    pub running: bool,
    pub exited: bool,
    pub finish_claimed: bool,
    pub completion_published: bool,
    pub notify_on_complete: bool,
    pub watch_patterns: bool,
    pub watch_disabled: bool,
}

pub fn retained_for_delivery(s: &ProcessState) -> bool {
    s.finish_claimed && !s.completion_published
}

pub type Event = Arc<Value>;
#[derive(Default)]
struct State {
    queued: VecDeque<Event>,
    owners: HashMap<String, usize>,
    copies: HashMap<String, usize>,
}

#[derive(Default)]
pub struct CompletionQueue {
    state: Mutex<State>,
    ready: Condvar,
}

fn owner(e: &Value) -> &str {
    e["owner_task_id"].as_str().unwrap_or("")
}

fn copy_id(e: &Value) -> &str {
    if e["type"] == "async_delegation" && !e["task_failure_notice"].as_bool().unwrap_or(false) {
        e["delegation_id"].as_str().unwrap_or("")
    } else {
        ""
    }
}

fn adjust(counts: &mut HashMap<String, usize>, id: &str, add: bool) {
    if id.is_empty() {
        return;
    }
    if add {
        *counts.entry(id.into()).or_default() += 1;
    } else if let Some(n) = counts.get_mut(id) {
        *n -= 1;
        if *n == 0 {
            counts.remove(id);
        }
    }
}

impl State {
    fn hold(&mut self, event: &Value, add: bool) {
        adjust(&mut self.owners, owner(event), add);
        adjust(&mut self.copies, copy_id(event), add);
    }
}

pub struct Held<'a> {
    queue: &'a CompletionQueue,
    events: Vec<Event>,
}

impl Held<'_> {
    pub fn events(&self) -> &[Event] {
        &self.events
    }
    pub fn release(self) {}
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut state = self.queue.state.lock().unwrap_or_else(|e| e.into_inner());
        for event in &self.events {
            state.hold(event, false);
        }
    }
}

impl CompletionQueue {
    pub fn put(&self, event: Value) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .queued
            .push_back(Arc::new(event));
        self.ready.notify_all();
    }

    pub fn copy_held(&self, id: &str) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .copies
            .contains_key(id)
    }

    /// Select by index outside the mutex. Match the original event identity on re-entry.
    pub fn take_ready(
        &self,
        timeout: Duration,
        skip: impl Fn(&Value) -> bool,
        select: impl FnOnce(&[Event]) -> Vec<usize>,
    ) -> Held<'_> {
        let snapshot = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let (state, _) = self
                .ready
                .wait_timeout_while(guard, timeout, |s| s.queued.iter().all(|v| skip(v)))
                .unwrap_or_else(|e| e.into_inner());
            if state.queued.iter().all(|v| skip(v)) {
                return Held {
                    queue: self,
                    events: vec![],
                };
            }
            state.queued.iter().cloned().collect::<Vec<_>>()
        };
        let wanted: HashSet<_> = select(&snapshot)
            .into_iter()
            .filter_map(|i| snapshot.get(i).map(Arc::as_ptr))
            .collect();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut events = Vec::new();
        for event in std::mem::take(&mut state.queued) {
            if wanted.contains(&Arc::as_ptr(&event)) {
                state.hold(&event, true);
                events.push(event);
            } else {
                state.queued.push_back(event);
            }
        }
        if !state.queued.is_empty() {
            self.ready.notify_all();
        }
        Held {
            queue: self,
            events,
        }
    }

    pub fn drained_for(&self, restore: impl FnOnce(), owns: impl Fn(&Value) -> bool) -> Held<'_> {
        restore();
        self.take_ready(
            Duration::ZERO,
            |_| false,
            |snapshot| {
                snapshot
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| owns(e).then_some(i))
                    .collect()
            },
        )
    }

    pub fn awaits_notification(
        &self,
        owners: &[&str],
        refresh: impl FnOnce() -> Vec<ProcessState>,
    ) -> bool {
        let ids: HashSet<_> = owners.iter().copied().filter(|o| !o.is_empty()).collect();
        if ids.is_empty() {
            return false;
        }
        if refresh().iter().any(|s| {
            ids.contains(s.owner_task_id.as_str())
                && ((s.running
                    && (s.notify_on_complete || (s.watch_patterns && !s.watch_disabled)))
                    || (s.notify_on_complete && s.exited && !s.completion_published))
        }) {
            return true;
        }
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        ids.iter().any(|id| state.owners.contains_key(*id))
            || state.queued.iter().any(|e| ids.contains(owner(e)))
    }
}
