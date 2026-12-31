//! Per-home revision fences. Host events, no polling or automatic grant refresh.
use super::provider_auth_health::{
    evaluate_provider_auth_health, AuthHealthStatus, Grant, ProviderAuthHealth, StaleReason,
    Verification, WATCHED_OAUTH_PROVIDERS,
};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};

pub const POLL_INTERVAL_SECONDS: u64 = 2;
pub const PROACTIVE_CHECK_INTERVAL_SECONDS: u64 = 120;

#[derive(Default)]
struct Slot {
    rev: u64,
    verified_rev: u64,
    rejected_generation: Option<u64>,
    health: Option<ProviderAuthHealth>,
}

#[derive(Default)]
pub struct Monitor {
    slots: BTreeMap<(PathBuf, String), Slot>,
    notifications: VecDeque<(PathBuf, ProviderAuthHealth)>,
}

impl Monitor {
    pub fn revision(&self, home: &Path, provider: &str) -> u64 {
        self.slots
            .get(&(home.into(), provider.trim().to_ascii_lowercase()))
            .map_or(0, |s| s.rev)
    }

    pub fn snapshot_provider_auth_health(&self, home: &Path) -> Vec<ProviderAuthHealth> {
        WATCHED_OAUTH_PROVIDERS
            .iter()
            .filter_map(|&p| {
                self.slots
                    .get(&(home.into(), p.into()))?
                    .health
                    .as_ref()
                    .filter(|h| h.status != AuthHealthStatus::Absent)
                    .cloned()
            })
            .collect()
    }

    /// Input generation is the local store's opaque change counter, never token material.
    pub fn publish(
        &mut self,
        home: &Path,
        health: ProviderAuthHealth,
        generation: u64,
        expected_rev: Option<u64>,
        verified: bool,
    ) -> bool {
        if !WATCHED_OAUTH_PROVIDERS.contains(&health.provider.as_str()) {
            return false;
        }
        let slot = self
            .slots
            .entry((home.into(), health.provider.clone()))
            .or_default();
        let rejected = health.reason == Some(StaleReason::ApiRejected401);
        let previous = slot.health.as_ref();
        let force = verified && health.status == AuthHealthStatus::Healthy;
        if expected_rev.is_some_and(|rev| {
            rev < slot.verified_rev
                || (rev != slot.rev && !rejected && slot.rejected_generation.is_some())
        }) {
            return false;
        }
        if !force
            && slot.rejected_generation == Some(generation)
            && health.status != AuthHealthStatus::Stale
        {
            return false;
        }
        let same = previous.is_some_and(|h| h.status == health.status && h.reason == health.reason);
        if rejected {
            slot.rev += 1;
            slot.rejected_generation = Some(generation);
        }
        if same && !force {
            return false;
        }
        if !rejected {
            slot.rev += 1;
        }
        if health.status == AuthHealthStatus::Healthy {
            slot.rejected_generation = None;
            if force {
                slot.verified_rev = slot.rev;
            }
        }
        slot.health = Some(health.clone());
        self.notifications.push_back((home.into(), health));
        true
    }

    pub fn notify_failed_turn_result(
        &mut self,
        home: &Path,
        profile: &str,
        result: &Value,
        generation: u64,
        now: f64,
    ) -> bool {
        let e = &result["error_surface"];
        if (result["failed"] != true && result["completed"] != false)
            || e["layer"] != "auth"
            || e["auth_kind"] != "oauth"
        {
            return false;
        }
        let Some(name) = e["provider"].as_str() else {
            return false;
        };
        let health = evaluate_provider_auth_health(
            name,
            profile,
            Grant::Healthy,
            Some(Verification::Rejected),
            now,
        );
        self.publish(home, health, generation, None, false)
    }

    pub fn next_notification(&mut self) -> Option<(PathBuf, ProviderAuthHealth)> {
        self.notifications.pop_front()
    }

    pub fn retire(&mut self, home: &Path) {
        self.slots.retain(|(p, _), _| p.as_path() != home);
        self.notifications.retain(|(p, _)| p.as_path() != home);
    }
}

pub const ORDERED_MATERIAL_KEYS: &[&str] = &[
    "id",
    "access_token",
    "refresh_token",
    "id_token",
    "expires_at",
    "expires_at_ms",
    "auth_type",
    "source",
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn delayed_verification_cannot_clear_a_new_live_failure() {
        let h = Path::new("one");
        let mut m = Monitor::default();
        let result = json!({"failed":true,"error_surface":{"layer":"auth","auth_kind":"oauth","provider":"anthropic"}});
        assert!(m.notify_failed_turn_result(h, "one", &result, 4, 1.0));
        let ok = evaluate_provider_auth_health(
            "anthropic",
            "one",
            Grant::Healthy,
            Some(Verification::Accepted),
            2.0,
        );
        assert!(!m.publish(h, ok.clone(), 4, Some(0), true));
        assert!(!m.publish(h, ok.clone(), 4, Some(1), false));
        assert!(m.publish(h, ok, 4, Some(1), true));
        assert!(m.snapshot_provider_auth_health(Path::new("two")).is_empty());
        assert_eq!(
            m.snapshot_provider_auth_health(h)[0].status,
            AuthHealthStatus::Healthy
        );
    }
}
