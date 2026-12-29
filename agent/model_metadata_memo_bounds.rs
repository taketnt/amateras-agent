use super::model_metadata_memo_keys::EndpointMemoKey;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub const CODEX_CACHE_MAX: usize = 128;
pub const ENDPOINT_MODEL_CACHE_TTL: Duration = Duration::from_secs(300);
#[derive(Default)]
pub struct EndpointMemo {
    entries: Mutex<BTreeMap<EndpointMemoKey, (Instant, Arc<Value>)>>,
}
impl EndpointMemo {
    pub fn remember_endpoint_models(&self, key: EndpointMemoKey, cache: Value) -> Arc<Value> {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, (stamp, _)| now.duration_since(*stamp) < ENDPOINT_MODEL_CACHE_TTL);
        let value = Arc::new(cache);
        map.insert(key, (now, value.clone()));
        value
    }
    pub fn get(&self, key: &EndpointMemoKey) -> Option<Arc<Value>> {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let (stamp, value) = map.get(key)?;
        if stamp.elapsed() < ENDPOINT_MODEL_CACHE_TTL {
            return Some(value.clone());
        }
        map.remove(key);
        None
    }
}
pub fn bound_codex_caches<T, U>(
    cache_key: &str,
    cache: &mut BTreeMap<String, (T, Instant)>,
    max_context: &mut BTreeMap<String, U>,
) {
    if cache.len() < CODEX_CACHE_MAX || cache.contains_key(cache_key) {
        return;
    }
    if let Some(key) = cache
        .iter()
        .min_by_key(|(_, pair)| pair.1)
        .map(|(k, _)| k.clone())
    {
        cache.remove(&key);
        max_context.remove(&key);
    }
}
