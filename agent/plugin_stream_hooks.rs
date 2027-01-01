//! Give each observer its own bounded queue. The host drains queues outside the stream loop.
use serde_json::Value;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
const CAPACITY: usize = 1024;
#[derive(Clone, Default)]
pub struct Observer {
    queue: Arc<Mutex<VecDeque<Value>>>,
    reasoning: bool,
}
impl Observer {
    pub fn new(reasoning: bool) -> Self {
        Self {
            reasoning,
            ..Self::default()
        }
    }
    pub fn enqueue(&self, event: &Value, reasoning: bool) -> bool {
        if reasoning && !self.reasoning {
            return false;
        }
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let dropped = q.len() == CAPACITY;
        if dropped {
            q.pop_front();
        }
        q.push_back(event.clone());
        !dropped
    }
    pub fn drain(&self) -> VecDeque<Value> {
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

crate::hermes_cli::config::readers! {
    Config {
        plugins_stream_reasoning_deltas ["plugins", "stream_reasoning_deltas"] => false,
    }
}

pub const QUEUE_SIZE: usize = 1024;
