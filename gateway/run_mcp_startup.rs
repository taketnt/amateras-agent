//! Explicit, profile-bound discovery. No boot-time connection or interactive OAuth.
use super::session_authorities::SessionAuthorities;
use crate::tools::mcp::{manager::MCPManager, runtime::ReconcileOutcome, transport::TransportHost};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
};
pub const CONCURRENT_PROFILES: usize = 4;
#[derive(Clone, PartialEq, Eq)]
pub struct Discovery {
    pub profile: String,
    pub home: PathBuf,
    generation: u64,
}
#[derive(Default)]
pub struct DiscoveryQueue {
    pending: VecDeque<Discovery>,
    active: BTreeMap<PathBuf, Discovery>,
    generation: u64,
    interrupted: bool,
}
impl DiscoveryQueue {
    pub fn queue_mcp_discovery<T>(
        &mut self,
        owners: &SessionAuthorities<T>,
        retiring: impl Fn(&T) -> bool,
    ) -> Result<usize, &'static str> {
        self.queue_selected(owners, retiring, None)
    }
    pub fn queue_selected<T>(
        &mut self,
        owners: &SessionAuthorities<T>,
        retiring: impl Fn(&T) -> bool,
        profile: Option<&str>,
    ) -> Result<usize, &'static str> {
        if self.interrupted {
            return Err("discovery stopped");
        }
        let mut count = 0;
        for p in owners.local_bots(retiring) {
            if profile.is_some_and(|name| name != p.name.as_str())
                || p.retiring
                || p.problem.is_some()
                || !p.home.is_absolute()
                || self.active.contains_key(&p.home)
                || self.pending.iter().any(|d| d.home == p.home)
            {
                continue;
            }
            self.generation = self
                .generation
                .checked_add(1)
                .ok_or("discovery generation exhausted")?;
            self.pending.push_back(Discovery {
                profile: p.name,
                home: p.home,
                generation: self.generation,
            });
            count += 1;
        }
        Ok(count)
    }
    pub fn start_mcp_discovery(&mut self) -> Vec<Discovery> {
        let mut ready = Vec::new();
        while !self.interrupted && self.active.len() < CONCURRENT_PROFILES {
            let Some(job) = self.pending.pop_front() else {
                break;
            };
            self.active.insert(job.home.clone(), job.clone());
            ready.push(job);
        }
        ready
    }
    pub fn cancel(&mut self, home: &Path) {
        self.pending.retain(|d| d.home != home);
        self.active.remove(home);
    }
    pub fn interrupt(&mut self) {
        self.interrupted = true;
        self.active.clear();
        self.pending.clear();
    }
    /// Register the locally configured servers only. The host subsequently calls
    /// MCPManager::connect and ::discover with the per-operation approval context.
    pub fn finish<T, H: TransportHost>(
        &mut self,
        job: &Discovery,
        owners: &SessionAuthorities<T>,
        retiring: impl Fn(&T) -> bool,
        manager: &mut MCPManager<H>,
        servers: Result<&Value, &'static str>,
    ) -> Result<ReconcileOutcome, &'static str> {
        if self.interrupted || self.active.get(&job.home) != Some(job) {
            return Err("stale discovery");
        }
        self.active.remove(&job.home);
        if manager.home() != job.home
            || !owners.local_bots(retiring).iter().any(|p| {
                p.home == job.home && p.name == job.profile && !p.retiring && p.problem.is_none()
            })
        {
            return Err("MCP profile mismatch");
        }
        manager.register_mcp_servers(servers?)
    }
    pub fn pending_homes(&self) -> BTreeSet<&Path> {
        self.pending.iter().map(|j| j.home.as_path()).collect()
    }
}
