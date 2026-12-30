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

#[test]
fn publish_sweeps_expired_catalogs_and_evicts_paired_context() {
    let memo = EndpointMemo::default();
    let old = ("old".into(), String::new());
    let new = ("new".into(), String::new());
    memo.entries.lock().unwrap().insert(
        old.clone(),
        (
            Instant::now() - ENDPOINT_MODEL_CACHE_TTL,
            Arc::new(Value::Null),
        ),
    );
    let published = memo.remember_endpoint_models(new.clone(), serde_json::json!({"a":1}));
    assert_eq!(memo.entries.lock().unwrap().len(), 1);
    assert!(Arc::ptr_eq(&published, &memo.get(&new).unwrap()));
    assert!(memo.get(&old).is_none());
    let now = Instant::now();
    let mut cache = BTreeMap::new();
    let mut max = BTreeMap::new();
    for i in 0..128 {
        cache.insert(i.to_string(), (i, now + Duration::from_secs(i)));
        max.insert(i.to_string(), i);
    }
    bound_codex_caches("1", &mut cache, &mut max);
    assert_eq!(cache.len(), 128);
    bound_codex_caches("new", &mut cache, &mut max);
    assert_eq!(cache.len(), 127);
    assert!(!cache.contains_key("0") && !max.contains_key("0"));
    assert_eq!(max.len(), 127);
}
