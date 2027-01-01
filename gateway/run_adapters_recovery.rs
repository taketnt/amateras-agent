//! Monotonic reconnect scheduling and resource conflict isolation.
use super::platform_registry::SUPPORTED;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct AdapterKey {
    profile: String,
    platform: String,
}
impl AdapterKey {
    pub fn new(profile: &str, platform: &str) -> Result<Self, &'static str> {
        if profile.is_empty()
            || profile.trim() != profile
            || profile.chars().any(char::is_control)
            || platform == "api_server"
            || !SUPPORTED.contains(&platform)
        {
            return Err("invalid adapter identity");
        }
        Ok(Self {
            profile: profile.into(),
            platform: platform.into(),
        })
    }
    pub fn profile(&self) -> &str {
        &self.profile
    }
    pub fn platform(&self) -> &str {
        &self.platform
    }
}
/// Host-issued opaque identifiers, never credentials.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceClaim {
    Credential([u8; 32]),
    Listener(String),
}
pub type Claims = BTreeSet<ResourceClaim>;
#[derive(Default)]
pub struct SecondaryConnectBatch {
    staged: Vec<(AdapterKey, Claims)>,
    deferred: Vec<(AdapterKey, Claims)>,
    pending: Claims,
}
impl SecondaryConnectBatch {
    pub fn checkpoint(&self) -> (usize, usize) {
        (self.staged.len(), self.deferred.len())
    }
    pub fn stage(&mut self, key: AdapterKey, claims: Claims) -> Result<bool, &'static str> {
        if claims.is_empty()
            || self
                .staged
                .iter()
                .chain(&self.deferred)
                .any(|(k, _)| k == &key)
        {
            return Err("missing claims or duplicate adapter");
        }
        let ready = self.pending.is_disjoint(&claims);
        self.pending.extend(claims.iter().cloned());
        if ready {
            self.staged.push((key, claims))
        } else {
            self.deferred.push((key, claims))
        }
        Ok(ready)
    }
    pub fn take_wave(&mut self) -> Vec<(AdapterKey, Claims)> {
        std::mem::take(&mut self.staged)
    }
    pub fn take_deferred(&mut self) -> Vec<(AdapterKey, Claims)> {
        self.pending = self
            .staged
            .iter()
            .flat_map(|(_, c)| c.iter().cloned())
            .collect();
        std::mem::take(&mut self.deferred)
    }
    pub fn rollback(&mut self, (s, d): (usize, usize)) {
        self.staged.truncate(s);
        self.deferred.truncate(d);
        self.pending = self
            .staged
            .iter()
            .chain(&self.deferred)
            .flat_map(|(_, c)| c.iter().cloned())
            .collect();
    }
}
pub fn is_token_contention(code: &str) -> bool {
    code.trim()
        .to_ascii_lowercase()
        .ends_with("_polling_conflict")
}
pub fn reconnect_backoff(attempt: u32) -> f64 {
    (30u32 << attempt.saturating_sub(1).min(4)).min(super::run::RECONNECT_BACKOFF_CAP) as f64
}
#[derive(Clone)]
pub struct Retry {
    pub attempts: u32,
    pub next_retry: f64,
    pub queued_at: f64,
    pub paused: bool,
    pub plugin_rearms: u8,
}
impl Retry {
    pub fn needs_attention(&self, now: f64, threshold: f64) -> bool {
        threshold > 0.0 && now - self.queued_at >= threshold
    }
}
#[derive(Default)]
pub struct RecoveryQueue {
    entries: BTreeMap<AdapterKey, Retry>,
    strikes: BTreeMap<AdapterKey, (u8, f64)>,
}
impl RecoveryQueue {
    pub fn get(&self, key: &AdapterKey) -> Option<&Retry> {
        self.entries.get(key)
    }
    pub fn forget(&mut self, key: &AdapterKey) {
        self.entries.remove(key);
        self.strikes.remove(key);
    }
    pub fn connected(&mut self, key: &AdapterKey) {
        self.entries.remove(key);
    }
    pub fn pause(&mut self, key: &AdapterKey, paused: bool) {
        if let Some(r) = self.entries.get_mut(key) {
            r.paused = paused
        }
    }
    /// Re-evaluate the currently bound profile on each inspection.
    pub fn needing_attention(&self, now: f64, config: &serde_json::Value) -> Vec<AdapterKey> {
        let threshold = super::run::reconnect_attention_after_secs(config);
        self.entries
            .iter()
            .filter(|(_, r)| r.needs_attention(now, threshold))
            .map(|(k, _)| k.clone())
            .collect()
    }
    pub fn due(&self, now: f64) -> Vec<AdapterKey> {
        self.entries
            .iter()
            .filter(|(_, r)| now.is_finite() && !r.paused && r.next_retry <= now)
            .map(|(k, _)| k.clone())
            .collect()
    }
    pub fn discount_suspended_wait(&mut self, waited_from: f64, planned: f64, now: f64) {
        let overrun = now - waited_from - planned;
        if !overrun.is_finite() || planned < 0.0 || overrun <= RECONNECT_SUSPEND_GAP_SECS {
            return;
        }
        for retry in self
            .entries
            .values_mut()
            .filter(|r| r.queued_at <= waited_from + planned)
        {
            retry.queued_at += overrun
        }
    }
    pub fn schedule(
        &mut self,
        key: &AdapterKey,
        now: f64,
        code: &str,
        retryable: bool,
    ) -> Result<f64, &'static str> {
        if !retryable || !now.is_finite() {
            self.forget(key);
            return Err("fatal");
        }
        let mut entry = self.entries.remove(key).unwrap_or(Retry {
            attempts: 0,
            next_retry: now,
            queued_at: now,
            paused: false,
            plugin_rearms: 0,
        });
        if code == "adapter_unavailable" {
            if entry.plugin_rearms >= MAX_PLUGIN_LOAD_REARMS {
                return Err("adapter_unavailable");
            }
            entry.plugin_rearms += 1;
        }
        entry.attempts = entry.attempts.saturating_add(1);
        let delay = if is_token_contention(code) {
            let (count, last) = self.strikes.entry(key.clone()).or_insert((0, now));
            if now - *last > TOKEN_CONTENTION_EPISODE_SECS {
                *count = 0
            }
            *last = now;
            *count = count.saturating_add(1);
            match *count {
                1 => 120.0,
                2 => 300.0,
                3 => 600.0,
                _ => return Err("token_in_use_elsewhere"),
            }
        } else {
            reconnect_backoff(entry.attempts)
        };
        entry.next_retry = now + delay;
        self.entries.insert(key.clone(), entry);
        Ok(delay)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct DeferredFirstStart {
        profile_home: std::path::PathBuf,
        config: serde_json::Value,
        build_print: serde_json::Value,
        takeover: bool,
        deps_ok: bool,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        load_rearms => 0,
        queued_at,
    }
}

pub const MAX_PLUGIN_LOAD_REARMS: u8 = 3;
pub const TOKEN_CONTENTION_EPISODE_SECS: f64 = 1800.0;
pub const RECONNECT_SUSPEND_GAP_SECS: f64 = 60.0;

crate::native::inputs::assign! {
    Info {
        set_load_rearms ["load_rearms"],
        set_queued_at ["queued_at"],
    }
    QueueInfo {
        set_attempts ["attempts"],
    }
}
