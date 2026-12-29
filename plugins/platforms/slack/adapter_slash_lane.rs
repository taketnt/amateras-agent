//! Reserve before doing lookups; hold the slot through the Gateway handoff.
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Condvar, Mutex},
};

#[derive(Default)]
struct Turn {
    ready: Mutex<bool>,
    changed: Condvar,
}

#[derive(Default)]
pub struct SlashHandoffLanes {
    queues: Mutex<HashMap<String, VecDeque<Arc<Turn>>>>,
}

#[must_use = "dropping a slot releases its place in the handoff queue"]
pub struct Slot<'a> {
    lanes: &'a SlashHandoffLanes,
    key: String,
    turn: Arc<Turn>,
}

impl SlashHandoffLanes {
    /// The key must already include the workspace and session scope.
    pub fn reserve(&self, key: &str) -> Slot<'_> {
        let mut queues = self.queues.lock().unwrap();
        let queue = queues.entry(key.to_owned()).or_default();
        let turn = Arc::new(Turn {
            ready: Mutex::new(queue.is_empty()),
            ..Turn::default()
        });
        queue.push_back(turn.clone());
        Slot {
            lanes: self,
            key: key.to_owned(),
            turn,
        }
    }
}

impl Slot<'_> {
    pub fn is_ready(&self) -> bool {
        *self.turn.ready.lock().unwrap()
    }

    /// Blocking wait for the synchronous adapter. No other session is locked.
    pub fn wait(&self) {
        let ready = self.turn.ready.lock().unwrap();
        drop(self.turn.changed.wait_while(ready, |open| !*open).unwrap());
    }

    pub fn release(self) {
        drop(self);
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut queues = self.lanes.queues.lock().unwrap();
        let queue = queues.get_mut(&self.key).unwrap();
        let index = queue
            .iter()
            .position(|slot| Arc::ptr_eq(slot, &self.turn))
            .unwrap();
        queue.remove(index);
        if queue.is_empty() {
            queues.remove(&self.key);
        } else if index == 0 {
            // A cancellation in the middle cannot let later commands pass the head.
            let next = &queue[0];
            *next.ready.lock().unwrap() = true;
            next.changed.notify_all();
        }
    }
}
