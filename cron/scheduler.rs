pub use super::scheduler_tick::{tick, TickError, TickOptions, TickRuntime};
use super::constants::is_recurring;
use super::env_settings::{cron_env_setting, Environment};
use super::jobs_time::{now_epoch, parse_aware};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub fn job_route_pinned(job: &Value) -> bool {
    ["provider", "model", "base_url"].iter().any(|k| {
        job[*k].as_str().is_some_and(|s| !s.trim().is_empty())
    })
}

pub fn cron_inactivity_seconds(scope: Environment<'_>) -> f64 {
    cron_env_setting(scope, "AMATERAS_CRON_TIMEOUT", "").trim().parse().unwrap_or(600.0)
}

pub fn inflight_min_allowance_minutes(scope: Environment<'_>, config: &Value) -> f64 {
    let raw = &config["cron"]["inflight_max_minutes"];
    raw.as_f64().or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0.0)
        .or_else(|| cron_env_setting(scope, "AMATERAS_CRON_INFLIGHT_MAX_MINUTES", "")
            .trim().parse().ok().filter(|n| *n > 0.0))
        .unwrap_or(30.0)
}

pub fn failure_streak_nudge(job: &Value, config: &Value) -> String {
    let raw = &config["cron"]["failure_nudge_threshold"];
    let threshold = raw.as_i64().or_else(|| raw.as_str()?.parse().ok()).unwrap_or(3);
    let streak = job["failure_streak"].as_i64().unwrap_or_default().saturating_add(1);
    if !is_recurring(job) || threshold <= 0 || streak < threshold {
        return String::new();
    }
    let name = ["name","id"].into_iter().filter_map(|k| job[k].as_str())
        .find(|s| !s.is_empty()).unwrap_or("this job");
    format!("\nThis job has failed {streak} runs in a row — worth a review. Fix its prompt/config, or pause it with \u{60}amateras cron pause {name}\u{60} (resume/remove also available) to stop the noise.")
}

pub fn repeat_alert_withheld(incident: &Value, hours: f64, now: f64) -> bool {
    hours > 0.0 && incident["alerted_at"].as_str().and_then(parse_aware)
        .is_some_and(|last| now - last < hours * 3600.0)
}

pub fn row_belongs_to_claim(row: &Value, started: f64) -> bool {
    row["claimed_at"].as_str().and_then(parse_aware).is_some_and(|t| t >= started)
}

type Key = (PathBuf, String);
struct Running {
    token: Arc<()>,
    started: f64,
    restart_safe: bool,
    wedged: bool,
}

#[derive(Default)]
pub struct RunningJobs {
    entries: Mutex<HashMap<Key, Running>>,
}

pub struct Registration<'a> {
    registry: &'a RunningJobs,
    key: Key,
    token: Arc<()>,
}

fn key(home: &Path, id: &str) -> Key {
    (home.canonicalize().unwrap_or_else(|_| home.to_path_buf()), id.into())
}

impl RunningJobs {
    pub fn try_register_running_job(&self, home: &Path, id: &str, admitted: bool) -> Option<Registration<'_>> {
        if !admitted { return None }
        let key = key(home, id);
        let mut entries = self.entries.lock().unwrap();
        if entries.contains_key(&key) { return None }
        let token = Arc::new(());
        entries.insert(key.clone(), Running {
            token: token.clone(), started: now_epoch(), restart_safe: false, wedged: false,
        });
        Some(Registration { registry: self, key, token })
    }

    pub fn is_job_running(&self, home: &Path, id: &str) -> bool {
        self.entries.lock().unwrap().contains_key(&key(home, id))
    }

    pub fn get_running_job_ids(&self, home: &Path) -> HashSet<String> {
        let root = key(home, "").0;
        self.entries.lock().unwrap().keys()
            .filter(|(dir, _)| *dir == root).map(|(_, id)| id.clone()).collect()
    }

    pub fn get_restart_wait_cron_counts(&self) -> Value {
        let entries = self.entries.lock().unwrap();
        let wedged = entries.values().filter(|r| r.wedged).count();
        let safe = entries.values().filter(|r| r.restart_safe && !r.wedged).count();
        json!({"awaitable":entries.len()-wedged-safe, "restart_safe":safe, "wedged":wedged})
    }

    pub fn release_before(&self, home: &Path, id: &str, cutoff: f64) -> bool {
        let k = key(home, id);
        let mut entries = self.entries.lock().unwrap();
        if entries.get(&k).is_some_and(|r| r.started < cutoff) {
            entries.remove(&k);
            return true;
        }
        false
    }
}

impl Registration<'_> {
    pub fn note_restart_safe_waiter(&self, safe: bool, wedged: bool) {
        let mut entries = self.registry.entries.lock().unwrap();
        if let Some(r) = entries.get_mut(&self.key).filter(|r| Arc::ptr_eq(&r.token, &self.token)) {
            r.restart_safe = safe;
            r.wedged = wedged;
        }
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        let mut entries = self.registry.entries.lock().unwrap();
        if entries.get(&self.key).is_some_and(|r| Arc::ptr_eq(&r.token, &self.token)) {
            entries.remove(&self.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_guard_does_not_release_new_owner() {
        let registry = RunningJobs::default();
        let root = Path::new(".");
        let first = registry.try_register_running_job(root, "x", true).unwrap();
        assert!(registry.try_register_running_job(root, "x", true).is_none());
        assert!(registry.release_before(root, "x", f64::INFINITY));
        let second = registry.try_register_running_job(root, "x", true).unwrap();
        second.note_restart_safe_waiter(true, true);
        drop(first);
        assert!(registry.is_job_running(root, "x"));
        assert_eq!(registry.get_restart_wait_cron_counts(), json!({"awaitable":0,"restart_safe":0,"wedged":1}));
        drop(second);
        assert!(!registry.is_job_running(root, "x"));
    }
}
