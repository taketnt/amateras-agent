//! Only the trusted host can acquire or release a live process group.
use super::process_registry::{ProcessKey, RegistryResult};
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Fate {
    Running,
    Exited,
    Reused,
    Unknown,
}
pub fn detached_host_fate(
    expected: &ProcessKey,
    alive: Option<bool>,
    observed: Option<u64>,
) -> Fate {
    if expected.pid.is_none_or(|p| p == 0) || expected.generation == 0 {
        return Fate::Unknown;
    }
    match (alive, observed) {
        (Some(false), _) => Fate::Exited,
        (Some(true), Some(n)) if n == expected.generation => Fate::Running,
        (Some(true), Some(_)) => Fate::Reused,
        _ => Fate::Unknown,
    }
}
#[derive(Default)]
pub struct OwnershipPolicy {
    pub windows: bool,
    pub jobs_outlive_host: bool,
    pub worker: bool,
    pub supervised: bool,
}
impl OwnershipPolicy {
    pub fn owns_job(&self, persist_on_release: bool) -> bool {
        !(self.windows
            || persist_on_release
            || self.jobs_outlive_host
            || self.worker
            || self.supervised)
    }
}
pub trait GroupHost {
    fn group_fate(&self, key: &ProcessKey) -> RegistryResult<Fate>;
    /// The host checks the generation atomically with the authorized change.
    fn set_owned(&mut self, key: &ProcessKey, owned: bool) -> RegistryResult<()>;
}
#[derive(Default)]
pub struct OwnedGroups(BTreeMap<u32, ProcessKey>);
impl OwnedGroups {
    pub fn take_handoff_group(
        &mut self,
        host: &mut impl GroupHost,
        key: &ProcessKey,
        policy: &OwnershipPolicy,
        persist: bool,
    ) -> RegistryResult<bool> {
        let pid = key.pid.filter(|&p| p != 0).ok_or("missing process group")?;
        if key.generation == 0 || host.group_fate(key)? != Fate::Running {
            return Err("process generation changed");
        }
        if self.0.get(&pid).is_some_and(|old| old != key) {
            return Err("process group conflict");
        }
        let keep = policy.owns_job(persist);
        host.set_owned(key, keep)?;
        if keep {
            self.0.insert(pid, key.clone());
        } else {
            self.0.remove(&pid);
        }
        Ok(keep)
    }
    pub fn release_job_group(
        &mut self,
        host: &mut impl GroupHost,
        key: &ProcessKey,
    ) -> RegistryResult<bool> {
        let pid = key.pid.ok_or("missing process group")?;
        if self.0.get(&pid) != Some(key) {
            return Ok(false);
        }
        match host.group_fate(key)? {
            Fate::Unknown => return Err("unverifiable process group"),
            Fate::Running => host.set_owned(key, false)?,
            Fate::Exited | Fate::Reused => {}
        }
        self.0.remove(&pid);
        Ok(true)
    }
    pub fn return_handoff_group(
        &mut self,
        host: &mut impl GroupHost,
        key: &ProcessKey,
    ) -> RegistryResult<()> {
        let pid = key.pid.ok_or("missing process group")?;
        if key.generation == 0
            || self.0.get(&pid).is_some_and(|old| old != key)
            || host.group_fate(key)? != Fate::Running
        {
            return Err("invalid handoff rollback");
        }
        host.set_owned(key, true)?;
        self.0.remove(&pid);
        Ok(())
    }
}
