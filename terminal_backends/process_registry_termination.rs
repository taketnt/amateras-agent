//! The host authorizes and revalidates each exact generation at dispatch.
use super::{
    process_registry::{Operation, ProcessHost, ProcessKey, ProcessRegistry, RegistryResult},
    process_registry_ownership::Fate,
};
use crate::tools::process_registry_access::Caller;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StopMode {
    Graceful,
    Force,
}
pub trait TerminationHost: ProcessHost {
    fn fate(&self, key: &ProcessKey) -> RegistryResult<Fate>;
    fn descendants(&self, parent: &ProcessKey) -> RegistryResult<Vec<ProcessKey>>;
    /// Verify live ownership and the generation of every target against the captured tree.
    fn signal(
        &mut self,
        caller: &Caller,
        root: &ProcessKey,
        target: &ProcessKey,
        mode: StopMode,
    ) -> RegistryResult<()>;
    fn settle(&mut self, targets: &[ProcessKey], timeout: Duration) -> RegistryResult<()>;
}
fn live(host: &impl TerminationHost, key: &ProcessKey) -> RegistryResult<bool> {
    if key.generation == 0 || key.pid.is_none_or(|n| n == 0) {
        return Err("unverifiable process identity");
    }
    match host.fate(key)? {
        Fate::Running => Ok(true),
        Fate::Exited => Ok(false),
        Fate::Reused => Err("process identity changed"),
        Fate::Unknown => Err("unverifiable process identity"),
    }
}
fn extend(
    host: &impl TerminationHost,
    root: &ProcessKey,
    targets: &mut Vec<ProcessKey>,
) -> RegistryResult<()> {
    for child in host.descendants(root)? {
        if let Some(prev) = targets.iter().find(|p| p.pid == child.pid) {
            if *prev != child {
                return Err("conflicting process identities");
            }
        } else if live(host, &child)? {
            targets.push(child)
        }
    }
    Ok(())
}
pub fn probe_survivors(
    host: &impl TerminationHost,
    targets: &[ProcessKey],
) -> RegistryResult<Vec<u32>> {
    let mut found = vec![];
    for target in targets {
        if live(host, target)? {
            let pid = target.pid.ok_or("missing PID")?;
            if !found.contains(&pid) {
                found.push(pid)
            }
        }
    }
    Ok(found)
}
impl<H: TerminationHost> ProcessRegistry<H> {
    pub fn terminate_host_pid(
        &mut self,
        caller: &Caller,
        id: &str,
        grace: Duration,
    ) -> RegistryResult<Vec<u32>> {
        let id = self.resolve(caller, id)?;
        let row = &self.rows[&id];
        if !row.running() {
            return Ok(vec![]);
        }
        let root = row.key.clone();
        self.host.authorize(caller, Operation::Kill(&root))?;
        if !live(&self.host, &root)? {
            return Ok(vec![]);
        }
        let mut targets = vec![root.clone()];
        extend(&self.host, &root, &mut targets)?;
        self.host.signal(caller, &root, &root, StopMode::Graceful)?;
        if !grace.is_zero() {
            self.host.settle(std::slice::from_ref(&root), grace)?
        }
        for child in &targets[1..] {
            if live(&self.host, child)? {
                self.host.signal(caller, &root, child, StopMode::Graceful)?
            }
        }
        if !grace.is_zero() {
            self.host.settle(&targets, grace)?;
            if live(&self.host, &root)? {
                extend(&self.host, &root, &mut targets)?
            }
            for target in &targets {
                if live(&self.host, target)? {
                    self.host.signal(caller, &root, target, StopMode::Force)?
                }
            }
        }
        self.host.settle(&targets, Duration::from_secs(1))?;
        probe_survivors(&self.host, &targets)
    }
}
