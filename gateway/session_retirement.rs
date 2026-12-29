//! Release resident session state only at an idle boundary.
use crate::persistence::{
    authority::admissions::AdmissionRepository, core::errors::PersistenceError,
};
use std::collections::{HashMap, HashSet};
pub const RESTORED_IDLE_S: f64 = 30.0;
#[derive(Default)]
pub struct Resident {
    pub route: String,
    pub platform: String,
    pub instance: u64,
    pub execution: u64,
    pub closed_stamp: Option<u64>,
    pub subscribers: usize,
    pub observers: usize,
    pub rescan: bool,
    pub settling: bool,
    pub shown: bool,
    pub detached: bool,
    pub detaching: bool,
    pub history_mount: bool,
    pub mutation_locked: bool,
    pub claim_locked: bool,
    pub other_task: bool,
    pub executing: bool,
    pub pending_close: bool,
    pub orphan_close: bool,
    pub reviewing: bool,
    pub retire_at: Option<f64>,
}
impl Resident {
    fn pinned(&self) -> bool {
        !matches!(self.platform.as_str(), "local" | "api_server")
            || self.subscribers > 0
            || self.observers > 0
            || self.rescan
            || self.settling
            || self.shown
            || self.detached
            || self.detaching
            || self.history_mount
            || self.mutation_locked
            || self.claim_locked
            || self.other_task
            || self.executing
            || self.pending_close
            || self.orphan_close
            || self.reviewing
    }
}
#[derive(Default)]
pub struct Retirement {
    pub sessions: HashMap<String, Resident>,
    pub launch_sources: HashMap<String, serde_json::Value>,
    pub retired_routes: HashMap<String, String>,
    pub retired_local: HashSet<String>,
}
impl Retirement {
    pub fn retire_idle(
        &mut self,
        repo: &impl AdmissionRepository,
        id: &str,
        instance: u64,
        target: &str,
    ) -> Result<bool, PersistenceError> {
        let Some(live) = self.sessions.get(id) else {
            return Ok(false);
        };
        if live.instance != instance || live.pinned() || repo.ledger_busy(id, target)? {
            return Ok(false);
        }
        if live.platform == "local" {
            self.retired_local.insert(id.into());
        }
        self.retired_routes.insert(id.into(), live.route.clone());
        self.launch_sources.remove(id);
        self.sessions.remove(id);
        Ok(true)
    }
    pub fn retire_closed(
        &mut self,
        repo: &impl AdmissionRepository,
        id: &str,
        instance: u64,
        target: &str,
        idle_stamp: u64,
    ) -> Result<bool, PersistenceError> {
        let Some(live) = self.sessions.get_mut(id).filter(|s| s.instance == instance) else {
            return Ok(false);
        };
        live.closed_stamp = Some(idle_stamp);
        if live.execution != idle_stamp {
            return Ok(false);
        }
        self.retire_idle(repo, id, instance, target)
    }
    pub fn retire_at_idle(
        &mut self,
        repo: &impl AdmissionRepository,
        id: &str,
        instance: u64,
        target: &str,
    ) -> Result<bool, PersistenceError> {
        let Some(live) = self.sessions.get(id) else {
            return Ok(false);
        };
        if live.platform == "local" && live.closed_stamp != Some(live.execution) {
            return Ok(false);
        }
        self.retire_idle(repo, id, instance, target)
    }
    pub fn restore_retired(
        &mut self,
        id: &str,
        now: f64,
        restore: impl FnOnce(bool) -> Option<Resident>,
    ) {
        if self.sessions.contains_key(id) {
            return;
        }
        if let Some(live) = restore(self.retired_local.contains(id)) {
            self.sessions.insert(id.into(), live);
            self.touch_restored(id, now, false)
        }
    }
    pub fn touch_restored(&mut self, id: &str, now: f64, listing_read: bool) {
        if !self.retired_routes.contains_key(id) {
            return;
        }
        if let Some(live) = self.sessions.get_mut(id) {
            if listing_read && live.retire_at.is_some() {
                return;
            }
            live.retire_at = Some(now + RESTORED_IDLE_S)
        }
    }
    pub fn retire_restored(
        &mut self,
        repo: &impl AdmissionRepository,
        id: &str,
        instance: u64,
        target: &str,
        now: f64,
    ) -> Result<bool, PersistenceError> {
        let Some(live) = self
            .sessions
            .get_mut(id)
            .filter(|l| l.instance == instance && l.retire_at.is_some_and(|t| t <= now))
        else {
            return Ok(false);
        };
        live.retire_at = None;
        if live.subscribers != 0 || live.platform.is_empty() {
            return Ok(false);
        }
        let done = self.retire_idle(repo, id, instance, target)?;
        if !done {
            self.touch_restored(id, now, false)
        }
        Ok(done)
    }
    pub fn forget_retired(&mut self, id: &str, evict: impl FnOnce(&str, bool)) {
        let local = self.retired_local.remove(id);
        if let Some(route) = self.retired_routes.remove(id) {
            evict(&route, local)
        }
    }
}
