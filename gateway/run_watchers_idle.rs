use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const IDLE_ACTION: &str = "idle";

pub fn idle_policy_seconds(agent: &Value) -> u64 {
    if agent["compression_enabled"] != true {
        return 0;
    }
    agent["compression_idle_compact_after_seconds"]
        .as_u64()
        .unwrap_or(0)
}

/// Snapshot across all profile adapters, with source events resolved to session keys.
#[derive(Default)]
pub struct Buffers {
    pub pending_messages: HashSet<String>,
    pub active_sessions: HashSet<String>,
    pub text_batches: HashSet<String>,
    pub queued_events: HashSet<String>,
    pub unkeyed_input: bool,
    pub batch_tasks: bool,
    pub text_debounce: bool,
}
impl Buffers {
    pub fn has_buffered_input(&self, key: &str) -> bool {
        [
            &self.pending_messages,
            &self.active_sessions,
            &self.text_batches,
            &self.queued_events,
        ]
        .into_iter()
        .any(|keys| keys.contains(key))
    }
    pub fn any_buffered_input(&self, admitted: &HashSet<String>) -> bool {
        self.unkeyed_input
            || self.batch_tasks
            || self.text_debounce
            || !self.text_batches.is_empty()
            || [
                &self.pending_messages,
                &self.active_sessions,
                &self.queued_events,
            ]
            .into_iter()
            .any(|keys| keys.iter().any(|k| !admitted.contains(k)))
    }
}

#[derive(Default)]
pub struct IdleStretches(HashMap<String, f64>);
impl IdleStretches {
    pub fn idle_due(&mut self, key: &str, agent: &Value, now: f64, buffers: &Buffers) -> bool {
        let idle = idle_policy_seconds(agent);
        let Some(last) = agent["_last_activity_ts"].as_f64() else {
            return false;
        };
        if idle == 0
            || !now.is_finite()
            || now - last < idle as f64
            || self.0.get(key) == Some(&last)
            || buffers.has_buffered_input(key)
        {
            return false;
        }
        self.0.insert(key.into(), last);
        true
    }
    pub fn forget_stretches(&mut self, live: &HashSet<String>) {
        self.0.retain(|k, _| live.contains(k));
    }
}

pub fn idle_admitted(
    agent: &Value,
    history: &[Value],
    native_auto_compaction: bool,
    now: f64,
    reference: Option<f64>,
    admit: impl FnOnce(&Value, &[Value], &str, f64) -> bool,
) -> bool {
    if native_auto_compaction {
        return false;
    }
    let last = reference
        .filter(|t| *t != 0.)
        .or_else(|| agent["_last_activity_ts"].as_f64())
        .filter(|t| *t != 0.)
        .unwrap_or(now);
    admit(
        agent,
        history,
        agent["_cached_system_prompt"].as_str().unwrap_or(""),
        now - last,
    )
}
