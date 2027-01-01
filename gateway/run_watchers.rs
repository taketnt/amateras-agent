//! Housekeeping, expiry and stall plans. The host confirms presentation and releases.
use super::{
    run_agent_cache::{Cache, Entry},
    run_watchers_idle::{Buffers, IdleStretches},
    session_stall::{
        format_session_stall_notification, resolve_session_idle_seconds_from_activity,
        should_clear_session_stall_notification, should_emit_session_stall_notification,
    },
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const HOUSEKEEPING_SECONDS: f64 = 300.;
pub const STORE_PRUNE_SECONDS: f64 = 3600.;
pub const STALL_INTERVAL: f64 = 30.;
pub const STALL_TIMEOUT_ENV: &str = "AMATERAS_SESSION_STALL_TIMEOUT";
pub const EXPIRY_CONCURRENCY: usize = 3;
pub fn stall_timeout(value: Option<&str>) -> f64 {
    value
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(300.)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Compact,
    Offload,
    Idle,
}
pub struct Edge {
    pub key: String,
    pub sid: String,
    pub generation: u64,
    pub action: Action,
}
#[derive(Default)]
pub struct Watchers {
    notified: HashSet<String>,
    jobs: HashMap<String, (String, u64)>,
    idle: IdleStretches,
    pending_release: HashMap<String, u64>,
    last_prune: f64,
}
impl Watchers {
    pub fn housekeeping<T>(
        &mut self,
        cache: &mut Cache<T>,
        now: f64,
        rss: Option<u64>,
        max_age_days: u64,
    ) -> (Vec<Entry<T>>, Option<u64>) {
        let evicted = cache.sweep(now, rss);
        let prune = if now - self.last_prune > STORE_PRUNE_SECONDS {
            self.last_prune = now;
            (max_age_days > 0).then_some(max_age_days)
        } else {
            None
        };
        (evicted, prune)
    }
    pub fn expiry_due(
        &mut self,
        cache: &Cache<Value>,
        now: f64,
        buffers: &Buffers,
        mut claim: impl FnMut(&Entry<Value>) -> Option<Action>,
    ) -> Vec<Edge> {
        let mut due = Vec::new();
        let mut live = HashSet::new();
        for item in cache.entries() {
            live.insert(item.key.clone());
            if self.jobs.len() >= EXPIRY_CONCURRENCY
                || item.running
                || self.jobs.contains_key(&item.key)
            {
                continue;
            }
            let Some(generation) = item.agent["run_generation"].as_u64() else {
                continue;
            };
            let action = if self.idle.idle_due(&item.key, &item.agent, now, buffers) {
                Some(Action::Idle)
            } else {
                claim(item)
            };
            let Some(action) = action else { continue };
            self.jobs
                .insert(item.key.clone(), (item.session_id.clone(), generation));
            due.push(Edge {
                key: item.key.clone(),
                sid: item.session_id.clone(),
                generation,
                action,
            });
        }
        self.idle.forget_stretches(&live);
        due
    }
    pub fn eligible(
        &self,
        edge: &Edge,
        live: &Entry<Value>,
        buffers: &Buffers,
        messages: usize,
        min: usize,
        idle_admitted: bool,
    ) -> bool {
        !live.running
            && live.key == edge.key
            && live.session_id == edge.sid
            && messages >= min
            && live.agent["run_generation"].as_u64() == Some(edge.generation)
            && self
                .jobs
                .get(&edge.key)
                .is_some_and(|(sid, g)| *sid == edge.sid && *g == edge.generation)
            && (edge.action != Action::Idle
                || (idle_admitted && !buffers.has_buffered_input(&edge.key)))
    }
    pub fn finish(&mut self, edge: &Edge) -> bool {
        if self
            .jobs
            .get(&edge.key)
            .is_some_and(|(sid, g)| *sid == edge.sid && *g == edge.generation)
        {
            self.jobs.remove(&edge.key);
            return true;
        }
        false
    }
    pub fn register_release(&mut self, key: &str, generation: u64) -> Option<u64> {
        self.pending_release.insert(key.into(), generation)
    }
    pub fn release_once(&mut self, key: &str, generation: u64) -> bool {
        if self.pending_release.get(key) != Some(&generation) {
            return false;
        }
        self.pending_release.remove(key);
        true
    }
    pub fn drain_releases(&mut self) -> Vec<(String, u64)> {
        self.pending_release.drain().collect()
    }
    pub fn stall_plans(
        &mut self,
        now: f64,
        timeout: f64,
        candidates: &HashMap<String, Value>,
        mut recheck: impl FnMut(&str) -> Option<Value>,
    ) -> Vec<(String, String)> {
        self.notified.retain(|k| candidates.contains_key(k));
        let mut out = Vec::new();
        for (key, activity) in candidates {
            let idle = resolve_session_idle_seconds_from_activity(activity, Some(now));
            if should_clear_session_stall_notification(timeout, idle, true) {
                self.notified.remove(key);
            }
            if !should_emit_session_stall_notification(
                timeout,
                idle,
                true,
                self.notified.contains(key),
            ) {
                continue;
            }
            let Some(fresh) = recheck(key) else { continue };
            let checked = resolve_session_idle_seconds_from_activity(&fresh, Some(now)).or(idle);
            if let Some(seconds) = checked.filter(|n| *n >= timeout) {
                out.push((key.clone(), format_session_stall_notification(seconds)));
            }
        }
        out
    }
    pub fn acknowledge_stall(&mut self, key: &str, sent: bool) {
        if sent {
            self.notified.insert(key.into());
        }
    }
}

pub const SESSION_STORE_PRUNE_INTERVAL: f64 = 3600.0;
pub const CACHE_EXPIRY_CONCURRENCY: usize = 3;

crate::native::inputs::selectors! {
    @module alternatives;
    Activity {
        last_activity_desc_or_last_activity_description ["last_activity_desc", "last_activity_description"],
        provenance_or_last_activity_provenance ["provenance", "last_activity_provenance"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Activity {
        last_activity_desc,
        last_activity_description,
        last_activity_provenance || "unknown",
        provenance,
    }
}
