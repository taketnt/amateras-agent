//! Owner-scoped state. Timers are supplied by the caller and fenced by generation.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Default)]
pub struct TtsLeases {
    holders: BTreeSet<String>,
    owners: BTreeMap<String, f64>,
    generation: u64,
    deadline: Option<f64>,
}
pub fn keep_warm_seconds(cfg: &Value) -> f64 {
    let raw = &cfg["keep_warm_seconds"];
    raw.as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(60.0)
        .max(0.0)
}
pub trait WarmHost {
    fn warm_local(&mut self, owner: &str, name: &str) -> Result<bool, &'static str>;
    fn release_owner(&mut self, owner: &str);
    fn drop_local_models(&mut self, name: Option<&str>) -> usize;
}
pub fn warm_tts_provider(host: &mut impl WarmHost, owner: &str, name: &str) -> &'static str {
    let key = name.trim().to_ascii_lowercase();
    if !matches!(key.as_str(), "piper" | "kittentts") {
        return "noop";
    }
    match host.warm_local(owner, &key) {
        Ok(true) => "loaded",
        Ok(false) => "cached",
        Err(_) => "error",
    }
}
impl TtsLeases {
    pub fn acquire_tts_lease(&mut self, lease: &str, owner: &str, cfg: &Value) -> usize {
        self.generation = self.generation.wrapping_add(1);
        self.deadline = None;
        self.holders.insert(lease.into());
        self.owners.insert(owner.into(), keep_warm_seconds(cfg));
        self.holders.len()
    }
    pub fn release_tts_lease(&mut self, lease: &str, now: f64) -> Option<(u64, f64)> {
        if !now.is_finite() || !self.holders.remove(lease) || !self.holders.is_empty() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        let delay = self
            .owners
            .values()
            .copied()
            .reduce(f64::max)
            .unwrap_or(60.0);
        self.deadline = Some(now + delay);
        Some((self.generation, now + delay))
    }
    pub fn release_after_keep_warm(
        &mut self,
        generation: u64,
        now: f64,
        host: &mut impl WarmHost,
    ) -> usize {
        if generation != self.generation
            || !self.holders.is_empty()
            || !self.deadline.is_some_and(|d| now >= d && now.is_finite())
        {
            return 0;
        }
        self.deadline = None;
        for owner in std::mem::take(&mut self.owners).keys() {
            host.release_owner(owner);
        }
        host.drop_local_models(None)
    }
    pub fn tts_lease_holders(&self) -> Vec<String> {
        self.holders.iter().cloned().collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reentry_cancels_timer() {
        let mut leases = TtsLeases::default();
        leases.acquire_tts_lease("a", "home", &Value::Null);
        assert_eq!(leases.release_tts_lease("a", 5.0), Some((2, 65.0)));
        leases.acquire_tts_lease("b", "home", &Value::Null);
        assert!(leases.deadline.is_none());
        assert_ne!(leases.generation, 2);
    }
}
