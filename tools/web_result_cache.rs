//! Memoize authorized searches within one profile and policy generation.
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub fn normalize_query(q: &str) -> String {
    q.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
pub fn bucket_limit(n: usize) -> usize {
    [10, 20, 50, 100]
        .into_iter()
        .find(|b| n <= *b)
        .unwrap_or(100)
}
pub fn ttl_seconds(config: &Value) -> f64 {
    let v = &config["web"]["cache_ttl_minutes"];
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(20.0)
        .clamp(1.0, 1440.0)
        * 60.0
}
pub fn cache_enabled(config: &Value) -> bool {
    let v = &config["web"]["cache_enabled"];
    v.is_null() || v == true
}
pub fn slice_search_response(mut response: Value, limit: usize) -> Value {
    if let Some(web) = response
        .get_mut("data")
        .and_then(|d| d.get_mut("web"))
        .and_then(Value::as_array_mut)
    {
        web.truncate(limit)
    }
    response
}
type Key = (String, String, String, usize);
#[derive(Default)]
struct Entry {
    value: Option<(Instant, Value)>,
}
#[derive(Default)]
pub struct SearchMemo {
    slots: Mutex<HashMap<Key, Arc<Mutex<Entry>>>>,
}
impl SearchMemo {
    /// The caller validates the current policy before lookup. Use None if profile identity is uncertain.
    pub fn search(
        &self,
        scope: Option<&str>,
        provider: &str,
        query: &str,
        limit: usize,
        config: &Value,
        fetch: impl FnOnce(usize) -> Value,
    ) -> Value {
        let Some(home) = scope
            .filter(|s| !s.trim().is_empty() && cache_enabled(config) && limit > 0 && limit <= 100)
        else {
            return fetch(limit);
        };
        let bucket = bucket_limit(limit);
        let key = (home.into(), provider.into(), normalize_query(query), bucket);
        let slot = {
            let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            slots.retain(|_, slot| {
                Arc::strong_count(slot) > 1
                    || slot
                        .try_lock()
                        .is_ok_and(|e| e.value.as_ref().is_some_and(|(end, _)| *end > now))
            });
            if slots.len() >= 500 && !slots.contains_key(&key) {
                drop(slots);
                return fetch(limit);
            }
            slots.entry(key).or_default().clone()
        };
        let mut entry = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((expiry, hit)) = &entry.value {
            if *expiry > Instant::now() {
                return slice_search_response(hit.clone(), limit);
            }
        }
        let result = fetch(bucket);
        if result["success"] == true {
            entry.value = Some((
                Instant::now() + Duration::from_secs_f64(ttl_seconds(config)),
                result.clone(),
            ));
        }
        slice_search_response(result, limit)
    }
}

crate::native::inputs::fields! {
    Response {
        data => {},
        success,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        content_sha256,
        fetched_at => 0,
        final_url,
        title => "",
    }
}

pub const DEFAULT_TTL_MINUTES: usize = 20;
pub const INDEX_MAX_ENTRIES: usize = 500;

crate::native::inputs::required! {
    Entry {
        file,
    }
    Out {
        data,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        content_sha256 ["content_sha256"],
        final_url ["final_url"],
    }
}

crate::native::inputs::assign! {
    Entry {
        set_final_url ["final_url"],
    }
}
