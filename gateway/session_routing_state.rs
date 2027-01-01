//! One generation timeline for route snapshots and per-key writes.
use serde_json::Value;
use std::{
    collections::{hash_map::DefaultHasher, BTreeMap, HashMap, HashSet},
    hash::{Hash, Hasher},
    sync::Mutex,
    time::{Duration, Instant},
};
pub const ROUTING_DB_RETRY_INTERVAL_S: u64 = 5;
#[derive(Default)]
pub struct RoutingIndexState {
    pub entries: BTreeMap<String, Value>,
    pub unparsed_routes: BTreeMap<String, Value>,
    pub loaded: bool,
    pub routing_db_loaded: bool,
    pub routing_fallback_baseline: Option<Value>,
    pub reconcile_in_progress: bool,
    pub retired_during_load: HashSet<String>,
    pub rows_pending: HashSet<String>,
    pub session_owner_hints: HashMap<String, String>,
    pub routing_generation: u64,
    pub last_full_snapshot_generation: u64,
    pub db_replace_floor: u64,
    pub key_revisions: HashMap<String, u64>,
    pub key_persistence_fences: HashMap<String, (u64, String)>,
    pub persisted_routing_generation: u64,
    pub fast_persisted_entries: HashMap<String, (u64, String)>,
    pub routing_db_sync_pending: bool,
    pub routing_db_retry_at: Option<Instant>,
}
impl RoutingIndexState {
    pub fn awaits_db_reconcile(&self) -> bool {
        !self.routing_db_loaded && self.routing_fallback_baseline.is_some()
    }
    pub fn route_keys_for_sessions_locked(&self, ids: &HashSet<String>) -> Vec<String> {
        let mut seen = HashSet::new();
        self.entries
            .iter()
            .chain(&self.unparsed_routes)
            .filter_map(|(key, row)| {
                if ids.contains(row["session_id"].as_str()?) && seen.insert(key) {
                    Some(key.clone())
                } else {
                    None
                }
            })
            .collect()
    }
    pub fn drop_routes_locked(&mut self, keys: &[String]) {
        for k in keys {
            self.entries.remove(k);
            self.unparsed_routes.remove(k);
            self.key_revisions.remove(k);
            self.key_persistence_fences.remove(k);
        }
    }
    pub fn next_generation_locked(&mut self) -> u64 {
        self.routing_generation = self
            .routing_generation
            .checked_add(1)
            .expect("route generation exhausted");
        self.routing_generation
    }
    pub fn next_full_snapshot_generation_locked(&mut self) -> u64 {
        self.last_full_snapshot_generation = self.next_generation_locked();
        self.last_full_snapshot_generation
    }
    pub fn bump_key_revision_locked(&mut self, key: &str) -> u64 {
        let rev = self.next_generation_locked();
        self.key_revisions.insert(key.into(), rev);
        rev
    }
    pub fn fence_route_locked(&mut self, key: &str, entry_json: String) -> u64 {
        let rev = self.bump_key_revision_locked(key);
        self.key_persistence_fences
            .retain(|_, (r, _)| *r > self.persisted_routing_generation);
        self.key_persistence_fences
            .insert(key.into(), (rev, entry_json));
        rev
    }
    pub fn mark_db_sync(&mut self, failed: bool, now: Instant) {
        self.routing_db_sync_pending = failed;
        if failed {
            self.routing_db_retry_at = Some(now + Duration::from_secs(ROUTING_DB_RETRY_INTERVAL_S))
        }
    }
    pub fn db_retry_due(&self, now: Instant) -> bool {
        self.routing_db_sync_pending && self.routing_db_retry_at.is_some_and(|t| now >= t)
    }
    pub fn db_index_replace_allowed(&self, generation: u64) -> bool {
        if self.routing_db_loaded {
            generation > self.db_replace_floor
        } else {
            self.routing_fallback_baseline.is_none()
        }
    }
}
#[derive(Default)]
pub struct SessionStoreHost {
    pub state: Mutex<RoutingIndexState>,
    pub load_lock: Mutex<()>,
    pub save_lock: Mutex<()>,
    stripes: [Mutex<()>; 32],
}
impl SessionStoreHost {
    pub fn key_write_lock(&self, key: &str) -> &Mutex<()> {
        let mut h = DefaultHasher::new();
        key.hash(&mut h);
        &self.stripes[h.finish() as usize % self.stripes.len()]
    }
}

crate::native::inputs::required! {
    Data {
        session_id,
    }
}
