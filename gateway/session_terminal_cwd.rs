//! Per-profile local terminal directories. A new conversation invalidates the old task key.
use crate::persistence::gateway::routing::{RoutingRepository, RoutingResult};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};
#[derive(Default)]
pub struct TurnCwd {
    owners: HashMap<String, Value>,
    cwd: HashMap<String, String>,
}
impl TurnCwd {
    pub fn get_session_cwd(&self, key: &str) -> Option<&str> {
        self.cwd.get(key).map(String::as_str)
    }
    pub fn record_session_cwd(&mut self, key: &str, dir: &str) {
        if !key.is_empty() && !dir.is_empty() {
            self.cwd.insert(key.into(), dir.into());
        }
    }
    pub fn restore_turn_cwd(
        &mut self,
        key: &str,
        entry: &Value,
        terminal: &Value,
    ) -> Option<Value> {
        let backend = terminal["TERMINAL_ENV"].as_str().unwrap_or_default();
        if key.is_empty()
            || !entry["metadata"].is_object()
            || !backend.is_empty() && !backend.trim().eq_ignore_ascii_case("local")
        {
            return None;
        }
        let token = entry.get("created_at")?;
        if self
            .owners
            .insert(key.into(), token.clone())
            .is_some_and(|old| old != *token)
        {
            self.cwd.remove(key);
        }
        if !self.cwd.contains_key(key) {
            if let Some(saved) = entry["metadata"]["terminal_cwd"]
                .as_str()
                .filter(|p| Path::new(p).is_absolute() && Path::new(p).is_dir())
            {
                self.record_session_cwd(key, saved)
            }
        }
        Some(token.clone())
    }
    pub fn persist_turn_cwd(
        &self,
        repo: &impl RoutingRepository,
        scope: &str,
        key: &str,
        token: &Value,
        entry: &mut Value,
    ) -> RoutingResult<bool> {
        if token.is_null()
            || entry["created_at"] != *token
            || !entry["metadata"].is_object()
            || self.owners.get(key) != Some(token)
        {
            return Ok(false);
        }
        let Some(dir) = self.get_session_cwd(key) else {
            return Ok(false);
        };
        if entry["metadata"]["terminal_cwd"] == dir {
            return Ok(false);
        }
        let mut next = entry.clone();
        next["metadata"]["terminal_cwd"] = json!(dir);
        repo.upsert_routing_entry(key, &next.to_string(), scope)?;
        *entry = next;
        Ok(true)
    }
    pub fn forget_turn_cwd(
        &mut self,
        repo: &impl RoutingRepository,
        scope: &str,
        key: &str,
        entry: &mut Value,
    ) -> RoutingResult<()> {
        self.cwd.remove(key);
        self.owners.remove(key);
        if !entry["metadata"]["terminal_cwd"].is_null() {
            entry["metadata"]["terminal_cwd"] = Value::Null;
            repo.upsert_routing_entry(key, &entry.to_string(), scope)?;
        }
        Ok(())
    }
}
