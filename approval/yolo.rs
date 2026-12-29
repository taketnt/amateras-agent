//! Explicit host-owned session flags. They confer no tool permission.
use serde_json::{json, Value};
use std::collections::HashSet;
#[derive(Default)]
pub struct SessionFlags {
    enabled: HashSet<String>,
    launch_applied: HashSet<String>,
    frozen: bool,
}
impl SessionFlags {
    pub fn freeze(&mut self) {
        self.frozen = true;
        self.enabled.clear();
    }
    pub fn enabled(&self, key: &str) -> bool {
        !self.frozen && self.enabled.contains(key)
    }
    pub fn toggle_session_yolo<E>(
        &mut self,
        key: &str,
        enabled: Option<bool>,
        persisted: bool,
        persist: impl FnOnce(bool) -> Result<(), E>,
    ) -> Result<bool, E> {
        if self.frozen || key.trim().is_empty() {
            return Ok(false);
        }
        let next = enabled.unwrap_or_else(|| !(persisted || self.enabled(key)));
        if !next {
            self.enabled.remove(key);
        }
        persist(next)?;
        if next {
            self.enabled.insert(key.to_owned());
        }
        Ok(next)
    }
    pub fn restore_session_yolo(&mut self, key: &str, persisted: bool) -> bool {
        !self.frozen && persisted && !key.trim().is_empty() && self.enabled.insert(key.to_owned())
    }
    pub fn apply_launch_yolo(&mut self, key: &str) {
        self.restore_gateway_yolo(key, None, true);
    }
    pub fn restore_gateway_yolo(&mut self, key: &str, persisted: Option<bool>, launch: bool) {
        if self.frozen
            || key.trim().is_empty()
            || (persisted.is_none() && !launch)
            || !self.launch_applied.insert(key.to_owned())
        {
            return;
        }
        if persisted.unwrap_or(launch) {
            self.enabled.insert(key.to_owned());
        } else {
            self.enabled.remove(key);
        }
    }
    pub fn transfer_session_yolo(&mut self, old: &str, new: &str) {
        if old.trim().is_empty() || new.trim().is_empty() || old == new {
            return;
        }
        super::preapproved::transfer(old, new);
        if self.enabled.remove(old) && !self.frozen {
            self.enabled.insert(new.to_owned());
        }
    }
    pub fn with_session_yolo(&self, config: Option<Value>, key: &str) -> Option<Value> {
        if !self.enabled(key) {
            return config;
        }
        let mut object = config
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        object.insert("yolo_mode".into(), json!(true));
        Some(Value::Object(object))
    }
}
