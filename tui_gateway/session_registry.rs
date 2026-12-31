//! Subscriptions are scoped to one connection. A superseded subscription cannot detach its successor.
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Default)]
pub struct Subscriptions(BTreeMap<String, Value>);
impl Subscriptions {
    pub fn register(&mut self, sid: &str, subscription: &Value) -> bool {
        if sid.is_empty()
            || subscription.is_null()
            || (!self.0.contains_key(sid) && self.0.len() >= 256)
        {
            return false;
        }
        self.0.insert(sid.into(), subscription.clone());
        true
    }
    pub fn active(&self, sid: &str) -> bool {
        self.0.contains_key(sid)
    }
    pub fn detach(&mut self, sid: &str, subscription: &Value) -> bool {
        if self.0.get(sid) != Some(subscription) {
            return false;
        }
        self.0.remove(sid);
        true
    }
    pub fn clear(&mut self) {
        self.0.clear()
    }
}
