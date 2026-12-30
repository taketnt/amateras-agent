//! Cache only routing identifiers from locally authenticated admissions.
use crate::gateway::run_adapters_recovery::AdapterKey;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Default)]
pub struct ScopeCache {
    entries: HashMap<(AdapterKey, String), Value>,
}
pub(super) fn valid(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && !s.chars().any(char::is_control)
}
impl ScopeCache {
    pub fn capture_scope(&mut self, key: &AdapterKey, source: &Value, fill_only: bool) -> bool {
        let Some(chat) = source["chat_id"].as_str().filter(|s| valid(s)) else {
            return false;
        };
        if source["platform"] != key.platform() || source["profile"] != key.profile() {
            return false;
        }
        let entry = self
            .entries
            .entry((key.clone(), chat.to_owned()))
            .or_insert_with(|| json!({}));
        for field in ["scope_id", "user_id", "chat_type"] {
            if fill_only && !entry[field].is_null() {
                continue;
            }
            if let Some(s) = source[field].as_str().filter(|s| valid(s)) {
                entry[field] = json!(s);
            }
        }
        true
    }
    pub fn with_cached_scope(
        &self,
        key: &AdapterKey,
        chat: &str,
        metadata: Option<&Value>,
    ) -> Option<Value> {
        let empty = json!({});
        let meta = metadata.unwrap_or(&empty).as_object()?;
        if !valid(chat) {
            return None;
        }
        for (k, v) in [
            ("profile", key.profile()),
            ("platform", key.platform()),
            ("chat_id", chat),
        ] {
            if meta
                .get(k)
                .is_some_and(|m| m != v && !(k == "profile" && (m.is_null() || m == "")))
            {
                return None;
            }
        }
        let cached = self.entries.get(&(key.clone(), chat.to_owned()));
        let mut result = Value::Object(meta.clone());
        result["profile"] = json!(key.profile());
        for k in ["scope_id", "user_id", "thread_id", "reply_to"] {
            let supplied = meta
                .get(k)
                .filter(|v| !matches!(k, "scope_id" | "user_id") || !(v.is_null() || *v == ""));
            if let Some(v) = supplied.or_else(|| cached?.get(k)) {
                result[k] = json!(v.as_str().filter(|s| valid(s))?);
            }
        }
        Some(result)
    }
    pub fn forget(&mut self, key: &AdapterKey) {
        self.entries.retain(|(adapter, _), _| adapter != key);
    }
}

#[test]
fn fill_missing_scope_without_dropping_caller_metadata() {
    let key = AdapterKey::new("p", "slack").unwrap();
    let mut cache = ScopeCache::default();
    assert!(cache.capture_scope(
        &key,
        &json!({"platform":"slack","profile":"p","chat_id":"c","scope_id":"s","user_id":"u"}),
        false
    ));
    let meta = json!({"scope_id":"","user_id":"other","notify":false,"thread_id":"t"});
    assert_eq!(
        cache.with_cached_scope(&key, "c", Some(&meta)),
        Some(
            json!({"profile":"p","scope_id":"s","user_id":"other","notify":false,"thread_id":"t"})
        )
    );
    assert!(cache
        .with_cached_scope(&key, "c", Some(&json!({"profile":"wrong"})))
        .is_none());
    cache.forget(&key);
    assert_eq!(
        cache.with_cached_scope(&key, "c", None),
        Some(json!({"profile":"p"}))
    );
}
