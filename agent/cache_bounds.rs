use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
};
pub fn drop_expired<K: Eq + Hash, V>(
    values: &mut HashMap<K, V>,
    stamps: &mut HashMap<K, f64>,
    ttl: f64,
    now: f64,
) {
    values.retain(|key, _| {
        if now - stamps.get(key).copied().unwrap_or_default() >= ttl {
            stamps.remove(key);
            false
        } else {
            true
        }
    })
}
pub fn evict_oldest<K: Eq + Hash + Clone, V>(
    cache: &mut HashMap<K, V>,
    key: &K,
    stamp: impl Fn(&V) -> f64,
    limit: usize,
) -> Option<K> {
    if cache.contains_key(key) || cache.len() < limit {
        return None;
    }
    let oldest = cache
        .iter()
        .min_by(|a, b| stamp(a.1).total_cmp(&stamp(b.1)))?
        .0
        .clone();
    cache.remove(&oldest);
    Some(oldest)
}
pub fn publish_lru<K: Eq, V>(
    table: &mut VecDeque<(K, V)>,
    key: K,
    value: V,
    limit: usize,
) -> Vec<K> {
    table.retain(|(k, _)| k != &key);
    table.push_back((key, value));
    let excess = table.len().saturating_sub(limit);
    table.drain(..excess).map(|(k, _)| k).collect()
}
pub fn live_loop_table<K: Eq + Hash, V: Default>(
    tables: &mut HashMap<K, V>,
    current: K,
    closed: impl Fn(&K) -> bool,
) -> &mut V {
    tables.retain(|k, _| k == &current || !closed(k));
    tables.entry(current).or_default()
}
