//! Recovery scheduling only. A claim does not transmit the message.
pub use super::platforms::base_delivery_ledger::{compute_obligation_id, DeliveryLedger};
use super::{
    dead_targets::{classify_dead_error, refused_for_good},
    platform_registry::{core_ships_platform, SUPPORTED},
};
use crate::persistence::{
    authority::coordination::{ClaimedObligation, RecordedOwner, RetryDue},
    core::errors::PersistenceError,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
type Result<T> = std::result::Result<T, PersistenceError>;
pub const MAX_ATTEMPTS: i64 = 3;
pub const STALE_AFTER_SECONDS: f64 = 86400.0;
pub const FLOOD_RETRY_DEFAULT_SECONDS: f64 = 60.0;
pub const FLOOD_RETRY_CAP_SECONDS: f64 = 900.0;
pub const FLOOD_RETRY_SLACK_SECONDS: f64 = 2.0;
pub const FLOOD_ERROR_PREFIX: &str = "flood_control:";
pub const RECOVERED_MARKER: &str =
    "♻️ Recovered reply — the gateway restarted during delivery, so this may be a duplicate:\n\n";
pub const RECONNECTED_MARKER:&str="♻️ Recovered reply — the messaging platform reconnected after the original delivery failed, so this may be a duplicate:\n\n";
pub const FLOOD_MARKER:&str="♻️ Recovered reply — the messaging platform's rate limit refused the original, so part of it may already have arrived above:\n\n";
pub fn ledger_enabled(config: &Value) -> bool {
    match config["gateway"].get("delivery_ledger") {
        Some(Value::String(s)) => !matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "0" | "no" | "false" | "off"
        ),
        Some(v) => !v.is_null() && v != false && v != 0,
        None => true,
    }
}
pub fn is_reconnect_only(error: &str) -> bool {
    matches!(
        error.trim().to_ascii_lowercase().as_str(),
        "send_path_degraded" | "relay routing metadata unavailable"
    )
}
fn raw_flood(text: &str) -> Option<f64> {
    let s = text
        .split_once("flood control exceeded")?
        .1
        .split_once("retry in")?
        .1;
    if !s.starts_with(char::is_whitespace) {
        return None;
    }
    let mut point = false;
    let digits: String = s
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit() || (*c == '.' && !std::mem::replace(&mut point, true)))
        .collect();
    digits.parse().ok()
}
pub fn is_flood_error(error: &str) -> bool {
    let s = error.trim().to_ascii_lowercase();
    s.starts_with(FLOOD_ERROR_PREFIX) || raw_flood(&s).is_some()
}
pub fn flood_wait_seconds(error: &str) -> f64 {
    let s = error.trim().to_ascii_lowercase();
    s.strip_prefix(FLOOD_ERROR_PREFIX)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .or_else(|| raw_flood(&s))
        .filter(|v| *v > 0.0 && v.is_finite())
        .unwrap_or(FLOOD_RETRY_DEFAULT_SECONDS)
}
pub fn flood_retry_delay(wait: f64) -> f64 {
    let wait = if wait.is_nan() {
        FLOOD_RETRY_DEFAULT_SECONDS
    } else {
        wait
    };
    wait.clamp(0.0, FLOOD_RETRY_CAP_SECONDS) + FLOOD_RETRY_SLACK_SECONDS
}
pub fn flood_not_before(updated: f64, error: &str) -> f64 {
    updated + flood_wait_seconds(error)
}
pub fn retry_not_before(updated: f64, error: &str, attempts: i64) -> Option<f64> {
    if is_flood_error(error) {
        return Some(flood_not_before(updated, error));
    }
    if is_reconnect_only(error) {
        return Some(updated);
    }
    if classify_dead_error(error).is_some() {
        return None;
    }
    [30.0, 120.0]
        .get(attempts as usize)
        .map(|delay| updated + delay)
}
pub fn routing_snapshot(metadata: &Value) -> Value {
    let mut out = json!({});
    for key in ["scope_id", "user_id", "profile"] {
        if let Some(v) = metadata[key].as_str().filter(|v| !v.trim().is_empty()) {
            out[key] = json!(v);
        }
    }
    out
}
fn claimed(row: ClaimedObligation) -> Value {
    let mut out = json!({"obligation_id":row.obligation_id,"session_key":row.session_key,"platform":row.platform,"chat_id":row.chat_id,"thread_id":row.thread_id,"content":row.content,"profile":row.profile,"attempts":row.attempts});
    if row.adopted {
        out["adopted"] = json!(true);
        out["not_before"] = json!(row.not_before);
        return out;
    }
    out["needs_marker"] = json!(row.needs_marker);
    if row.runtime_recovery {
        out["runtime_recovery"] = json!(true)
    }
    if let Some(s) = row.marker {
        out["marker"] = json!(s)
    }
    if let Some(s) = row.last_error {
        out["last_error"] = json!(s)
    }
    let metadata = row
        .routing_metadata
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null);
    out["routing_metadata"] = routing_snapshot(&metadata);
    out
}
pub struct Obligation<'a> {
    pub id: &'a str,
    pub session_key: &'a str,
    pub platform: &'a str,
    pub chat_id: &'a str,
    pub thread_id: Option<&'a str>,
    pub content: &'a str,
    pub profile: Option<&'a str>,
}
impl DeliveryLedger<'_> {
    pub fn record_obligation(&self, r: &Obligation<'_>, metadata: &Value) -> Result<()> {
        if !self.enabled || !core_ships_platform(r.platform) {
            return Ok(());
        }
        self.store.record_delivery_obligation(
            r.id,
            r.session_key,
            r.platform,
            r.chat_id,
            r.thread_id,
            r.content,
            r.profile,
            self.owner,
            Some(&routing_snapshot(metadata).to_string()),
        )
    }
    pub fn record_crash_left_reply(&self, r: &Obligation<'_>, since: f64) -> Result<()> {
        if !self.enabled || !core_ships_platform(r.platform) {
            return Ok(());
        }
        self.store.record_crash_left_reply(
            r.id,
            r.session_key,
            r.platform,
            r.chat_id,
            r.thread_id,
            r.content,
            since,
            r.profile,
        )
    }
    pub fn mark_attempting(&self, id: &str) -> Result<()> {
        self.store.mark_obligation_attempting(id)
    }
    pub fn mark_delivered(&self, id: &str) -> Result<()> {
        self.store.mark_obligation_delivered(id)
    }
    pub fn mark_failed(&self, id: &str, error: &str) -> Result<()> {
        self.store.mark_obligation_failed(id, error)
    }
    pub fn mark_refused(&self, id: &str, result: &Value, error: &str) -> Result<bool> {
        let permanent = refused_for_good(result);
        if permanent {
            self.store.mark_obligation_abandoned(id, error)?
        } else {
            self.mark_failed(id, error)?
        }
        Ok(permanent)
    }
    pub fn release_runtime_claim(&self, id: &str, error: &str) -> Result<bool> {
        if self.owner.started_at.is_none() {
            return Ok(false);
        }
        self.store
            .release_runtime_obligation_claim(id, error, self.owner)
    }
    pub fn pending_resume_sessions(&self) -> Result<HashSet<String>> {
        self.store.list_pending_obligation_sessions()
    }
    pub fn sweep_recoverable(
        &self,
        now: f64,
        platforms: Option<&HashSet<String>>,
        targets: Option<&HashSet<(String, String)>>,
        confirmed_dead: impl Fn(&RecordedOwner) -> bool,
    ) -> Result<Vec<Value>> {
        if !self.enabled {
            return Ok(vec![]);
        }
        let allowed = SUPPORTED
            .into_iter()
            .filter(|p| platforms.is_none_or(|set| set.contains(*p)))
            .map(str::to_owned)
            .collect();
        let dead = self
            .store
            .list_obligation_owners()?
            .into_iter()
            .filter(confirmed_dead)
            .collect();
        Ok(self
            .store
            .sweep_recoverable_obligations(Some(now), Some(&allowed), targets, self.owner, &dead)?
            .into_iter()
            .map(claimed)
            .collect())
    }
    pub fn sweep_failed_for_runtime(
        &self,
        platform: &str,
        now: f64,
        profile: Option<&str>,
        relay_reconnected: bool,
    ) -> Result<Vec<Value>> {
        if !self.enabled || self.owner.started_at.is_none() || !core_ships_platform(platform) {
            return Ok(vec![]);
        }
        let mut due = vec![];
        for row in self
            .store
            .list_runtime_retry_candidates(platform, profile, self.owner)?
        {
            let err = row.last_error.as_deref().unwrap_or_default();
            let t = if relay_reconnected && err == "relay transport not connected" {
                Some(now)
            } else {
                retry_not_before(row.updated_at, err, row.attempts)
            };
            if let Some(not_before) = t {
                due.push(RetryDue {
                    obligation_id: row.obligation_id,
                    updated_at: row.updated_at,
                    last_error: row.last_error,
                    attempts: row.attempts,
                    not_before,
                })
            }
        }
        Ok(self
            .store
            .sweep_failed_obligations_for_runtime(platform, Some(now), profile, self.owner, &due)?
            .into_iter()
            .map(claimed)
            .collect())
    }
    pub fn pending_retries(&self, now: f64) -> Result<Vec<Value>> {
        if !self.enabled || self.owner.started_at.is_none() {
            return Ok(vec![]);
        }
        let mut earliest = BTreeMap::new();
        for row in self.store.list_owned_failed_obligations(self.owner)? {
            let err = row.last_error.as_deref().unwrap_or_default();
            if !core_ships_platform(&row.platform)
                || is_reconnect_only(err)
                || row.attempts >= MAX_ATTEMPTS
                || now - row.created_at > STALE_AFTER_SECONDS
            {
                continue;
            }
            if let Some(due) = retry_not_before(row.updated_at, err, row.attempts) {
                let key = (
                    row.platform,
                    row.adapter_profile
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "default".into()),
                );
                let t = earliest.entry(key).or_insert(due);
                *t = t.min(due);
            }
        }
        Ok(earliest
            .into_iter()
            .map(|((p, a), t)| json!({"platform":p,"profile":a,"not_before":t}))
            .collect())
    }
}

crate::hermes_cli::config::readers! {
    Config {
        gateway_delivery_ledger ["gateway", "delivery_ledger"] => true,
    }
}

crate::native::patterns::compiled!(
    RAW_FLOOD_PATTERN,
    r#"(?i)flood control exceeded.*?retry in\s+(\d+(?:\.\d+)?)"#
);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        gateway || {},
    }
}
