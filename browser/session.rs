use super::session_lifecycle::session_has_expired;
use serde_json::Value;
use std::collections::BTreeMap;
pub const LOCAL_SUFFIX: &str = "::local";
pub const REAL_PROFILE_SUFFIX: &str = "::rp";
pub fn is_local_sidecar_key(key: &str) -> bool {
    key.ends_with(LOCAL_SUFFIX)
}
pub fn owner_task_id(key: &str) -> &str {
    let key = key.strip_suffix(LOCAL_SUFFIX).unwrap_or(key);
    let key = key.strip_suffix(REAL_PROFILE_SUFFIX).unwrap_or(key);
    key.rsplit_once('@').map_or(key, |(task, _)| task)
}
pub struct Session {
    pub name: String,
    pub launcher_key: String,
    pub generation: u64,
    pub metadata: Value,
    pub last_activity: f64,
}
#[derive(Default)]
pub struct Sessions(BTreeMap<(String, String), Session>);
impl Sessions {
    pub fn publish(&mut self, home: &str, key: &str, session: Session) -> Result<(), &'static str> {
        if home.trim().is_empty()
            || owner_task_id(key).trim().is_empty()
            || session.name.is_empty()
            || key.contains(REAL_PROFILE_SUFFIX)
            || !session.last_activity.is_finite()
        {
            return Err("invalid isolated browser session");
        }
        let id = (home.to_string(), key.to_string());
        if self.0.contains_key(&id) {
            return Err("session already active");
        }
        self.0.insert(id, session);
        Ok(())
    }
    pub fn session_for_task(&self, home: &str, task: &str) -> Option<&Session> {
        let task = if task.is_empty() { "default" } else { task };
        self.0.get(&(home.into(), task.into())).or_else(|| {
            self.0
                .iter()
                .find(|((h, k), _)| {
                    h == home && owner_task_id(k) == task && !is_local_sidecar_key(k)
                })
                .map(|(_, s)| s)
        })
    }
    pub fn reuse(
        &mut self,
        home: &str,
        key: &str,
        generation: u64,
        now: f64,
        alive: impl FnOnce(&Session) -> bool,
    ) -> Option<&Session> {
        let s = self.0.get_mut(&(home.into(), key.into()))?;
        if !now.is_finite()
            || s.generation != generation
            || session_has_expired(&s.metadata, now)
            || !alive(s)
        {
            return None;
        }
        s.last_activity = s.last_activity.max(now);
        Some(s)
    }
    pub fn release(&mut self, home: &str, key: &str, generation: u64) -> Option<(Session, bool)> {
        let id = (home.into(), key.into());
        if self.0.get(&id)?.generation != generation {
            return None;
        }
        let s = self.0.remove(&id)?;
        let unused = !self
            .0
            .values()
            .any(|other| other.launcher_key == s.launcher_key);
        Some((s, unused))
    }
    /// Capture exact generations before retiring a profile. Never resolve a
    /// reused task name to its replacement during cleanup.
    pub fn profile_keys(&self, home: &str) -> Vec<(String, u64)> {
        self.0
            .iter()
            .filter(|((h, _), _)| h == home)
            .map(|((_, key), s)| (key.clone(), s.generation))
            .collect()
    }
    pub fn idle_keys(&self, home: &str, now: f64, timeout: f64) -> Vec<String> {
        self.0
            .iter()
            .filter(|((h, _), s)| {
                h == home
                    && (session_has_expired(&s.metadata, now)
                        || timeout > 0.0 && now - s.last_activity >= timeout)
            })
            .map(|((_, k), _)| k.clone())
            .collect()
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "BROWSER_INACTIVITY_TIMEOUT",
        InputType::Integer,
        None,
    )]
};

pub const BROWSER_ORPHAN_REAP_INTERVAL: usize = 300;
pub const MAX_INACTIVITY_CLEANUP_FAILURES: usize = 3;
pub const STALE_ENDPOINT_RETRIES: usize = 2;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        cdp_url,
        features || {},
        shared_profile,
    }
    Features {
        lightpanda,
        sandbox,
    }
    SessionInfo {
        cdp_url,
        features || {},
        session_name => "",
    }
}

crate::native::inputs::required! {
    Info {
        features,
        session_name,
    }
    SessionInfo {
        cdp_url,
        real_profile_choice,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    SessionInfo {
        real_profile_choice ["real_profile_choice"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    SessionInfo {
        launcher_key,
    }
}

crate::native::inputs::assign! {
    Info {
        set_cdp_url ["cdp_url"],
    }
    SessionInfo {
        set_cdp_url ["cdp_url"],
    }
}

crate::native::inputs::checks! {
    Features {
        has_lightpanda ["lightpanda"] truthy,
        has_sandbox ["sandbox"] truthy,
    }
    SessionInfo {
        has_cdp_url ["cdp_url"] truthy,
    }
}
