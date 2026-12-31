//! A lease reserves capacity until dropped. No credential material or refresh I/O is owned here.
use super::{entries::Entry, providers::serves, seeding};
use crate::agent::{
    credential_pool_admin,
    credential_pool_selection::{choose, eligible, Strategy},
};
use serde_json::Value;
use std::sync::{Arc, Mutex, MutexGuard};
struct State {
    entries: Vec<Entry>,
    active: Vec<usize>,
    cursor: usize,
    limit: usize,
    strategy: Strategy,
}
impl State {
    fn pick(&self, endpoint: &str, model: &str, now: f64, random: usize) -> Option<usize> {
        if !now.is_finite() {
            return None;
        }
        let sole = self
            .entries
            .iter()
            .filter(|e| !e.dead && serves(&e.endpoint, endpoint))
            .count()
            <= 1;
        let indices: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(i, e)| {
                self.active[*i] < self.limit && eligible(e, endpoint, model, now, sole)
            })
            .map(|(i, _)| i)
            .collect();
        choose(&indices, &self.entries, self.strategy, self.cursor, random)
    }
}
#[derive(Clone)]
pub struct Pool(Arc<Mutex<State>>);
pub struct Lease {
    owner: Pool,
    index: usize,
    id: String,
    model: String,
}
impl Pool {
    pub fn new(
        provider: &str,
        mut entries: Vec<Entry>,
        limit: usize,
        strategy: Strategy,
    ) -> Result<Self, &'static str> {
        let mut unique = std::collections::BTreeSet::new();
        if limit == 0
            || entries
                .iter()
                .any(|e| e.id.is_empty() || !unique.insert(e.id.clone()))
        {
            return Err("invalid pool configuration");
        }
        seeding::normalize(provider, &mut entries);
        let active = vec![0; entries.len()];
        Ok(Self(Arc::new(Mutex::new(State {
            entries,
            active,
            cursor: 0,
            limit,
            strategy,
        }))))
    }
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn peek(&self, endpoint: &str, model: &str, now: f64, random: usize) -> Option<String> {
        let s = self.lock();
        let i = s.pick(endpoint, model, now, random)?;
        Some(s.entries[i].id.clone())
    }
    pub fn acquire(&self, endpoint: &str, model: &str, now: f64, random: usize) -> Option<Lease> {
        let mut s = self.lock();
        let index = s.pick(endpoint, model, now, random)?;
        s.active[index] += 1;
        s.cursor = (index + 1) % s.entries.len();
        let row = &mut s.entries[index];
        row.count = row.count.saturating_add(1);
        Some(Lease {
            owner: self.clone(),
            id: row.id.clone(),
            model: model.into(),
            index,
        })
    }
    pub fn reset_status(&self, id: &str, now: f64) -> bool {
        let mut s = self.lock();
        let Some(i) = s.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        if s.active[i] != 0 || !now.is_finite() {
            return false;
        }
        credential_pool_admin::reset_status(&mut s.entries[i], now);
        true
    }
    pub fn status(&self, now: f64) -> Vec<Value> {
        self.lock()
            .entries
            .iter()
            .map(|e| e.status_snapshot(now))
            .collect()
    }
    pub fn logins(&self, current: Option<&str>, now: f64) -> Vec<Value> {
        self.lock()
            .entries
            .iter()
            .filter_map(|e| super::logins::view(e, current, now))
            .collect()
    }
}
impl Lease {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn fail(self, status: u16, reason: &str, context: &Value, now: f64) {
        let mut state = self.owner.lock();
        let entry = &mut state.entries[self.index];
        entry.fail(status, reason, context, now)
    }
    pub fn defer_model(
        self,
        kind: crate::agent::credential_pool_errors::Kind,
        until: f64,
        now: f64,
        usage_window: bool,
    ) {
        self.owner.lock().entries[self.index].models.record(
            &self.model,
            now,
            until,
            kind,
            usage_window,
        )
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.owner.lock().active[self.index] -= 1
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("HOME", InputType::Text, None)]
};

pub fn lookup_pool_row_sync_display(key: &str) -> Option<&'static str> {
    match key {
        "anthropic" => Some("Anthropic"),
        "openai-codex" => Some("Codex"),
        "xai-oauth" => Some("xAI"),
        _ => None,
    }
}

pub fn matches_single_use_refresh_providers(value: &str) -> bool {
    matches!(value, "openai-codex" | "xai-oauth" | "anthropic")
}
