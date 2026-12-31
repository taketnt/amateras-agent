use super::request_utils::is_safe_next_path;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
#[derive(Default)]
pub struct Completed(BTreeMap<[u8; 32], (u64, String)>);
impl Completed {
    pub fn record(&mut self, state: &str, landing: &str, now: u64) -> bool {
        if state.is_empty() || !is_safe_next_path(landing) {
            return false;
        }
        self.0.retain(|_, (expiry, _)| *expiry > now);
        if self.0.len() >= 1024 {
            return false;
        }
        self.0.insert(
            Sha256::digest(state).into(),
            (now.saturating_add(120), landing.into()),
        );
        true
    }
    pub fn completed(&self, state: &str, now: u64) -> Option<&str> {
        let key: [u8; 32] = Sha256::digest(state).into();
        self.0
            .get(&key)
            .filter(|(expiry, _)| *expiry > now)
            .map(|(_, s)| s.as_str())
    }
}
