//! Completion ownership spans the queue-to-consumer handoff. A held batch
//! releases its owner and delegation counts on drop, including during unwind.
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

pub type Event = Arc<Value>;

#[derive(Clone, Default)]
pub struct ProcessState {
    pub owner_task_id: String,
    pub running: bool,
    pub notify_on_complete: bool,
    pub watch_patterns: bool,
    pub watch_disabled: bool,
    pub finish_claimed: bool,
    pub exited: bool,
    pub completion_set: bool,
}

pub fn retained_for_delivery(s: &ProcessState) -> bool {
    s.finish_claimed && !s.completion_set
}

fn owner(event: &Value) -> &str {
    event["owner_task_id"].as_str().unwrap_or_default()
}

fn copy_id(event: &Value) -> &str {
    if event["type"] == "async_delegation" && event["task_failure_notice"] != true {
        event["delegation_id"].as_str().unwrap_or_default()
    } else {
        ""
    }
}

fn adjust(counts: &mut HashMap<String, usize>, key: &str, hold: bool) {
    if key.is_empty() {
        return;
    }
    if hold {
        *counts.entry(key.to_owned()).or_default() += 1;
    } else if let Some(n) = counts.get_mut(key) {
        *n -= 1;
        if *n == 0 {
            counts.remove(key);
        }
    }
}

#[derive(Default)]
struct State {
    pending: VecDeque<Event>,
    held: HashMap<String, usize>,
    copies: HashMap<String, usize>,
}

impl State {
    fn adjust(&mut self, event: &Value, hold: bool) {
        adjust(&mut self.held, owner(event), hold);
        adjust(&mut self.copies, copy_id(event), hold);
    }
}

#[derive(Default)]
pub struct CompletionQueue {
    state: Mutex<State>,
    ready: Condvar,
}

impl CompletionQueue {
    pub fn put(&self, event: Value) {
        self.state
            .lock()
            .unwrap()
            .pending
            .push_back(Arc::new(event));
        self.ready.notify_all();
    }

    pub fn copy_held(&self, id: &str) -> bool {
        self.state.lock().unwrap().copies.contains_key(id)
    }
}

pub struct Held<'a> {
    queue: &'a CompletionQueue,
    events: Vec<Event>,
}

impl std::ops::Deref for Held<'_> {
    type Target = [Event];
    fn deref(&self) -> &[Event] {
        &self.events
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut state = self.queue.state.lock().unwrap();
        for event in &self.events {
            state.adjust(event, false);
        }
    }
}

pub fn release(events: Held<'_>) {
    drop(events)
}

pub type Selection<'a> = dyn FnOnce(&[Event]) -> Vec<Event> + 'a;

/// The readiness predicate runs under the mutex. Selection runs outside it,
/// and must return clones of the same Arcs, not equal-valued replacements.
pub fn take_ready<'a>(
    queue: &'a CompletionQueue,
    timeout: Duration,
    skip: Option<&dyn Fn(&Value) -> bool>,
    select: Option<Box<Selection<'_>>>,
) -> Held<'a> {
    let mut held = Held {
        queue,
        events: Vec::new(),
    };
    let waiting = |state: &mut State| state.pending.iter().all(|e| skip.is_some_and(|f| f(e)));
    let guard = queue.state.lock().unwrap();
    let (guard, timed) = queue
        .ready
        .wait_timeout_while(guard, timeout, waiting)
        .unwrap();
    if timed.timed_out() {
        return held;
    }
    let seen: Vec<_> = guard.pending.iter().cloned().collect();
    drop(guard);
    let selected = match select {
        Some(select) => select(&seen),
        None => seen.clone(),
    };
    let wanted: HashSet<_> = selected.iter().map(Arc::as_ptr).collect();
    let mut state = queue.state.lock().unwrap();
    let mut rest = VecDeque::new();
    while let Some(event) = state.pending.pop_front() {
        if wanted.contains(&Arc::as_ptr(&event)) {
            state.adjust(&event, true);
            held.events.push(event);
        } else {
            rest.push_back(event);
        }
    }
    state.pending = rest;
    if !state.pending.is_empty() {
        queue.ready.notify_all();
    }
    held
}

pub fn drained_for(
    queue: &CompletionQueue,
    restore: impl FnOnce(),
    owns: impl Fn(&Value) -> bool,
) -> Held<'_> {
    restore();
    take_ready(
        queue,
        Duration::ZERO,
        None,
        Some(Box::new(|seen| {
            seen.iter().filter(|event| owns(event)).cloned().collect()
        })),
    )
}

/// Supply running and retained sessions in one registry snapshot.
pub fn awaits_notification<'a>(
    queue: &CompletionQueue,
    sessions: impl IntoIterator<Item = &'a ProcessState>,
    owner_task_ids: &[&str],
) -> bool {
    let owners: HashSet<_> = owner_task_ids
        .iter()
        .copied()
        .filter(|s| !s.is_empty())
        .collect();
    if owners.is_empty() {
        return false;
    }
    if sessions.into_iter().any(|s| {
        owners.contains(s.owner_task_id.as_str())
            && ((s.running && (s.notify_on_complete || (s.watch_patterns && !s.watch_disabled)))
                || (s.exited && s.notify_on_complete && !s.completion_set))
    }) {
        return true;
    }
    let state = queue.state.lock().unwrap();
    owners.iter().any(|key| state.held.contains_key(*key))
        || state.pending.iter().any(|e| owners.contains(owner(e)))
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Evt {
        owner_task_id || "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ownership_survives_handoff_and_interim_does_not_claim_copy() {
        let q = CompletionQueue::default();
        q.put(json!({"type":"async_delegation","owner_task_id":"a","delegation_id":"d","task_failure_notice":true}));
        q.put(json!({"type":"async_delegation","owner_task_id":"b","delegation_id":"d"}));
        let a = drained_for(&q, || {}, |e| owner(e) == "a");
        assert_eq!(a.len(), 1);
        assert!(!q.copy_held("d"));
        assert!(awaits_notification(&q, [], &["a"]));
        release(a);
        assert!(!awaits_notification(&q, [], &["a"]));
        let b = take_ready(&q, Duration::ZERO, None, None);
        assert!(q.copy_held("d"));
        drop(b);
        assert!(!q.copy_held("d"));
    }

    #[test]
    fn selection_is_by_identity_and_can_reenter_the_queue() {
        let q = CompletionQueue::default();
        q.put(json!({"owner_task_id":"x"}));
        assert!(take_ready(&q, Duration::ZERO, Some(&|_| true), None).is_empty());
        let first = take_ready(
            &q,
            Duration::ZERO,
            None,
            Some(Box::new(|seen| {
                q.put((*seen[0]).clone());
                seen.to_vec()
            })),
        );
        assert_eq!(first.len(), 1);
        assert_eq!(take_ready(&q, Duration::ZERO, None, None).len(), 1);
    }

    #[test]
    fn running_watch_and_exited_notifier_remain_observable() {
        let q = CompletionQueue::default();
        let mut s = ProcessState {
            owner_task_id: "a".into(),
            running: true,
            watch_patterns: true,
            ..Default::default()
        };
        assert!(awaits_notification(&q, [&s], &["a"]));
        s.watch_disabled = true;
        assert!(!awaits_notification(&q, [&s], &["a"]));
        s.running = false;
        s.finish_claimed = true;
        s.exited = true;
        s.notify_on_complete = true;
        assert!(retained_for_delivery(&s));
        assert!(awaits_notification(&q, [&s], &["a"]));
        s.completion_set = true;
        assert!(!awaits_notification(&q, [&s], &["a"]));
    }
}
