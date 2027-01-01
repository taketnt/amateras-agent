//! Keep model context provenance separate for each Amateras home and endpoint.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const MAX_RECORDS: usize = 512;

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct ContextKey(PathBuf, String, String);

impl ContextKey {
    pub fn new(home: &Path, model: &str, base_url: &str) -> Self {
        Self(
            home.to_owned(),
            model.trim().to_owned(),
            base_url.trim().trim_end_matches('/').to_owned(),
        )
    }
}

#[derive(Default)]
pub struct Resolution {
    defaulted: bool,
    unconfirmed: bool,
    last_defaulted: Option<u64>,
}

impl Resolution {
    pub fn mark_context_defaulted(&mut self) {
        self.defaulted = true;
    }

    pub fn mark_context_unconfirmed(&mut self) {
        self.unconfirmed = true;
    }

    pub fn last_defaulted_context_length(&self) -> Option<u64> {
        self.last_defaulted
    }
}

#[derive(Default)]
pub struct ContextRecords {
    defaults: HashMap<ContextKey, u64>,
    confirmed: HashMap<ContextKey, u64>,
}

impl ContextRecords {
    pub fn confirm_context_length(&mut self, key: ContextKey, length: u64) {
        if self.confirmed.len() >= MAX_RECORDS {
            self.confirmed.clear();
        }
        self.confirmed.insert(key, length);
    }

    pub fn was_context_confirmed(&self, key: &ContextKey, length: u64) -> bool {
        self.confirmed.get(key) == Some(&length)
    }

    pub fn was_context_defaulted(&self, key: &ContextKey, length: u64) -> bool {
        self.defaults.get(key) == Some(&length)
    }

    /// A nested resolution propagates flags only on success. No lock is held
    /// over the callback and callers can isolate concurrent resolution scopes.
    pub fn records_context_defaults<E>(
        &mut self,
        parent: &mut Resolution,
        key: ContextKey,
        offline: bool,
        config_context_length: Option<u64>,
        resolve: impl FnOnce(&mut Self, &mut Resolution) -> Result<u64, E>,
    ) -> Result<u64, E> {
        let mut current = Resolution::default();
        let length = resolve(self, &mut current)?;
        parent.defaulted |= current.defaulted;
        parent.unconfirmed |= current.unconfirmed;
        parent.last_defaulted = current.defaulted.then_some(length);
        if offline {
            return Ok(length);
        }
        if current.defaulted {
            if self.defaults.len() >= MAX_RECORDS {
                self.defaults.clear();
            }
            self.defaults.insert(key.clone(), length);
        } else {
            self.defaults.remove(&key);
        }
        if config_context_length.unwrap_or_default() == 0 {
            if current.defaulted || current.unconfirmed {
                self.confirmed.remove(&key);
            } else {
                self.confirm_context_length(key, length);
            }
        }
        Ok(length)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        base_url,
        config_context_length,
        model,
    }
}
