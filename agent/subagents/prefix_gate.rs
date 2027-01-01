//! Coordination only. The host starts and cancels children.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};
fn cohort_key(c: &Value) -> Option<[u8; 32]> {
    if c["_use_prompt_caching"] != true || c["pool_size"].as_u64().unwrap_or(0) > 1 {
        return None;
    }
    let scope = c["credential_scope"].as_str().filter(|s| !s.is_empty())?;
    let mut names: Vec<_> = c["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    names.sort_unstable();
    let key = json!([
        c["provider"],
        c["base_url"],
        c["model"],
        c["api_mode"],
        c["_delegate_profile_home"],
        scope,
        c["ephemeral_system_prompt"],
        names
    ]);
    Some(Sha256::digest(key.to_string().as_bytes()).into())
}
pub struct PrefixCacheGate {
    leaders: Vec<Option<usize>>,
    ready: Mutex<Vec<bool>>,
    wake: Condvar,
    max_wait: Duration,
}
impl PrefixCacheGate {
    pub fn for_children(children: &[Value], seconds: f64) -> Option<Self> {
        if children.len() < 2 || !seconds.is_finite() || seconds <= 0.0 {
            return None;
        }
        let mut groups = HashMap::new();
        let mut leaders = vec![None; children.len()];
        for (i, c) in children.iter().enumerate() {
            if let Some(key) = cohort_key(c) {
                let first = *groups.entry(key).or_insert(i);
                if i != first {
                    leaders[i] = Some(first);
                }
            }
        }
        if leaders.iter().all(Option::is_none) {
            return None;
        }
        Some(Self {
            leaders,
            ready: Mutex::new(vec![false; children.len()]),
            wake: Condvar::new(),
            max_wait: Duration::from_secs_f64(seconds.min(60.0)),
        })
    }
    pub fn leader_of(&self, i: usize) -> Option<usize> {
        self.leaders.get(i).copied().flatten()
    }
    pub fn response_started_or_finished(&self, i: usize) {
        if let Ok(mut state) = self.ready.lock() {
            if let Some(v) = state.get_mut(i) {
                *v = true;
                self.wake.notify_all();
            }
        }
    }
    pub fn wait(&self, i: usize, stop_requested: impl Fn() -> bool) -> bool {
        if i >= self.leaders.len() || stop_requested() {
            return false;
        }
        let Some(first) = self.leader_of(i) else {
            return true;
        };
        let start = Instant::now();
        loop {
            if stop_requested() {
                return false;
            }
            let Ok(state) = self.ready.lock() else {
                return false;
            };
            let remaining = self.max_wait.saturating_sub(start.elapsed());
            if state[first] || remaining.is_zero() {
                return true;
            }
            if self
                .wake
                .wait_timeout(state, remaining.min(Duration::from_millis(50)))
                .is_err()
            {
                return false;
            }
        }
    }
}

pub const POLL_S: f64 = 0.05;
