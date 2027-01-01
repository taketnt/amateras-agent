//! Bound the number of remembered values per profile. Explicitly clear on logout.
use std::collections::VecDeque;
#[derive(Default)]
pub struct Vault(VecDeque<String>);
impl Vault {
    pub fn register(&mut self, s: &str) -> bool {
        if s.trim().is_empty() || s.len() > 131072 {
            return false;
        }
        self.0.retain(|old| old != s);
        self.0.push_front(s.into());
        self.0.truncate(64);
        true
    }
    pub fn clear(&mut self) {
        self.0.clear()
    }
    pub fn values(&self) -> Vec<String> {
        let mut values: Vec<_> = self.0.iter().cloned().collect();
        values.sort_by_key(|s| std::cmp::Reverse(s.len()));
        values
    }
}

pub const VAULT_REDACTION_MAX_PER_PROFILE: usize = 64;
