//! One local slot assignment. The host owns durable transactions and scheduler lifecycle.
use crate::cron::scheduler_provider::scheduler_for_profile_mode;
use serde_json::Value;
use std::collections::BTreeSet;
pub const TICKER_STOP_TIMEOUT_S: u64 = 5;
pub const APPLY_TIMEOUT_S: u64 = 12;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Invalid,
    Locked,
    Claimed,
    Unavailable,
}
pub struct Policy {
    pub managed: bool,
    pub pinned: BTreeSet<String>,
    pub allowed: BTreeSet<String>,
}
fn same_or_child(key: &str, parent: &str) -> bool {
    key == parent
        || key
            .strip_prefix(parent)
            .is_some_and(|tail| tail.starts_with('.'))
}
fn merge(dst: &mut Value, patch: &Value, policy: &Policy, parent: &str) -> Result<(), Failure> {
    let fields = patch.as_object().ok_or(Failure::Invalid)?;
    if !dst.is_object() {
        return Err(Failure::Locked);
    }
    for (name, v) in fields {
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        {
            return Err(Failure::Invalid);
        }
        let lower = name.to_ascii_lowercase();
        if [
            "auth",
            "token",
            "password",
            "secret",
            "key",
            "credential",
            "cookie",
            "env",
            "command",
            "exec",
            "script",
            "proxy",
            "url",
            "endpoint",
            "provider",
        ]
        .iter()
        .any(|s| lower.contains(*s))
        {
            return Err(Failure::Locked);
        }
        let path = if parent.is_empty() {
            name.clone()
        } else {
            format!("{parent}.{name}")
        };
        if policy.pinned.iter().any(|pin| same_or_child(&path, pin)) {
            return Err(Failure::Locked);
        }
        if v.is_object() {
            if v.as_object().is_none_or(|v| v.is_empty()) {
                return Err(Failure::Invalid);
            }
            if dst.get(name.as_str()).is_none() {
                if policy.pinned.iter().any(|pin| same_or_child(pin, &path)) {
                    return Err(Failure::Locked);
                }
                dst[name] = serde_json::json!({});
            }
            merge(&mut dst[name], v, policy, &path)?;
        } else {
            if policy.pinned.iter().any(|pin| same_or_child(pin, &path))
                || !policy.allowed.contains(&path)
                || !(v.is_boolean() || v.is_number() || v.is_string())
                || dst[name].is_object()
            {
                return Err(Failure::Locked);
            }
            dst[name] = v.clone();
        }
    }
    Ok(())
}
pub fn protected_merge(current: &Value, patch: &Value, policy: &Policy) -> Result<Value, Failure> {
    if policy.managed && patch.as_object().is_none_or(|p| !p.is_empty()) {
        return Err(Failure::Locked);
    }
    let mut result = current.clone();
    merge(&mut result, patch, policy, "")?;
    Ok(result)
}
pub enum Swap {
    Unchanged,
    StopBeforeSwitch { timeout_s: u64 },
}
pub fn scheduler_change(current: &str, requested: &str, multiplex: bool, running: bool) -> Swap {
    if !running || current == scheduler_for_profile_mode(requested, multiplex) {
        Swap::Unchanged
    } else {
        Swap::StopBeforeSwitch {
            timeout_s: TICKER_STOP_TIMEOUT_S,
        }
    }
}
pub struct Slot {
    pub generation: u64,
    pub claimed: bool,
    pub config: Value,
    pub policy: Policy,
}
pub trait LocalStore {
    fn snapshot(&self) -> Result<Slot, Failure>;
    /// Validate the final public settings, then atomically compare generation, reserve the
    /// unclaimed slot, merge configuration and publish the private marker. Never start services.
    fn commit_once(&mut self, generation: u64, config: Value) -> Result<(), Failure>;
}
pub fn apply_claim(store: &mut impl LocalStore, patch: &Value) -> Result<(), Failure> {
    let slot = store.snapshot()?;
    if slot.claimed {
        return Err(Failure::Claimed);
    }
    let config = protected_merge(&slot.config, patch, &slot.policy)?;
    store.commit_once(slot.generation, config)
}
