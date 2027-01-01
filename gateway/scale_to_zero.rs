//! Local idle eligibility only. No cloud suspend calls.
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
pub const SCALE_TO_ZERO_ENV: &str = "AMATERAS_SCALE_TO_ZERO";
pub fn scale_to_zero_enabled(value: Option<&str>) -> bool {
    matches!(
        value
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true" | "yes" | "on"
    )
}
pub fn parse_idle_timeout_seconds(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .map(|m| m * 60.0)
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(120.0)
}
pub fn messaging_is_relay_only_or_absent(platforms: &[String]) -> bool {
    platforms
        .iter()
        .all(|p| p.trim().eq_ignore_ascii_case("relay"))
}
pub fn should_arm(enabled: bool, relay_only: bool, wake_url: Option<&str>) -> bool {
    enabled && relay_only && wake_url.is_some_and(|s| !s.trim().is_empty())
}
pub fn is_idle(active: usize, elapsed: f64, timeout: f64, background: bool) -> bool {
    active == 0 && !background && elapsed.is_finite() && elapsed >= timeout && timeout > 0.0
}
pub fn dashboard_client_heartbeat_path(home: &Path) -> PathBuf {
    home.join("state/dashboard_clients.heartbeat")
}
pub fn dashboard_client_last_seen(path: &Path, now: f64) -> Option<f64> {
    match fs::metadata(path).and_then(|m| m.modified()) {
        Ok(t) => Some(
            t.duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64().min(now))
                .unwrap_or(now),
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => Some(now),
    }
}
pub fn profile_has_durable_work(home: &Path, read: impl FnOnce(&Path) -> io::Result<bool>) -> bool {
    let db = home.join("state.db");
    match db.try_exists() {
        Ok(false) => false,
        Ok(true) => read(&db).unwrap_or(true),
        Err(_) => true,
    }
}
pub struct IdleSnapshot {
    pub agents: usize,
    pub cron: Option<usize>,
    pub api: Option<usize>,
    pub runtime: Option<usize>,
    pub relay_busy: Option<bool>,
    pub durable_busy: Option<bool>,
    pub background: bool,
    pub last_inbound: f64,
    pub last_client: Option<f64>,
}
impl IdleSnapshot {
    pub fn gateway_is_idle(&self, now: f64, timeout: f64) -> bool {
        if !self.last_inbound.is_finite() || self.last_client.is_some_and(|t| !t.is_finite()) {
            return false;
        }
        let work = [self.cron, self.api, self.runtime]
            .into_iter()
            .fold(self.agents, |sum, n| sum.saturating_add(n.unwrap_or(1)));
        let latest = self
            .last_client
            .map_or(self.last_inbound, |t| t.max(self.last_inbound));
        is_idle(
            work,
            now - latest,
            timeout,
            self.background || self.relay_busy.unwrap_or(true) || self.durable_busy.unwrap_or(true),
        )
    }
}

pub const DEFAULT_IDLE_TIMEOUT_MINUTES: usize = 2;
pub const BROKERED_SUSPEND_TIMEOUT_S: f64 = 40.0;
pub const FLY_FREEZE_GRACE_S: f64 = 15.0;
pub const FLY_FREEZE_GRACE_TICK_S: f64 = 0.25;
pub const SUSPEND_RETRY_S: f64 = 60.0;
