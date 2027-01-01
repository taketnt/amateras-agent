//! Explicit host-driven MCP discovery. Enqueuing, waiting and handling timers
//! cannot start an external process. Only the authorized manager performs I/O.
use super::mcp_security::validate_mcp_server_entry;
use crate::{
    approval::context::ApprovalContext,
    tools::mcp::{
        manager::MCPManager,
        models::{canonical_digest, mcp_server_enabled},
        policy::{valid_identifier, McpPolicy},
        transport::TransportHost,
    },
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

pub fn resolve_discovery_timeout(
    config: &Value,
    explicit: Option<f64>,
    single_query: bool,
) -> Duration {
    let (key, fallback) = if single_query {
        ("mcp_single_query_discovery_timeout", 15.0)
    } else {
        ("mcp_discovery_timeout", 1.5)
    };
    let raw = &config[key];
    let value = explicit.map(|s| s.max(0.)).or_else(|| {
        raw.as_f64()
            .or_else(|| raw.as_str()?.parse().ok())
            .filter(|s| *s > 0.)
    });
    value
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
        .unwrap_or_else(|| Duration::from_secs_f64(fallback))
}
pub fn discovery_registered_servers(status: &[Value]) -> bool {
    status
        .iter()
        .any(|row| row["connected"] == true || row["status"] == "lazy")
}
#[derive(Default)]
pub struct ServerFilter(Option<Vec<String>>);
impl ServerFilter {
    pub fn set_mcp_server_filter(&mut self, raw: &Value) -> Option<&[String]> {
        let items: Vec<_> = match raw {
            Value::Null => vec![],
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) if a.iter().all(Value::is_string) => {
                a.iter().filter_map(Value::as_str).collect()
            }
            _ => {
                self.0 = Some(vec![]);
                return self.get_mcp_server_filter();
            }
        };
        let names: Vec<_> = items
            .into_iter()
            .flat_map(|s| s.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        self.0 = if names.is_empty() || names.iter().any(|s| s == "all" || s == "*") {
            None
        } else {
            Some(names)
        };
        self.get_mcp_server_filter()
    }
    pub fn get_mcp_server_filter(&self) -> Option<&[String]> {
        self.0.as_deref()
    }
    fn allows(&self, name: &str) -> bool {
        self.0
            .as_ref()
            .is_none_or(|names| names.iter().any(|n| n == name))
    }
    pub fn servers_awaiting_connect<H: TransportHost>(
        &self,
        manager: &MCPManager<H>,
    ) -> Vec<String> {
        manager
            .mcp_servers_awaiting_connect()
            .into_iter()
            .filter(|s| self.allows(s))
            .collect()
    }
}
#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub enum DiscoveryState {
    Queued,
    Running,
    Complete,
    Interrupted,
    Failed,
}
struct Work {
    home: PathBuf,
    servers: BTreeMap<String, String>,
    state: Mutex<DiscoveryState>,
    changed: Condvar,
}
#[derive(Clone)]
pub struct BootDiscovery(Arc<Work>);
impl BootDiscovery {
    pub fn home(&self) -> &Path {
        &self.0.home
    }
    pub fn servers(&self) -> impl Iterator<Item = &str> {
        self.0.servers.keys().map(String::as_str)
    }
    pub fn state(&self) -> DiscoveryState {
        *self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn discovery_stopped(&self) -> bool {
        self.state() == DiscoveryState::Interrupted
    }
    fn transition(&self, from: &[DiscoveryState], to: DiscoveryState) -> bool {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        if !from.contains(&*state) {
            return false;
        }
        *state = to;
        self.0.changed.notify_all();
        true
    }
    pub fn join_mcp_discovery(&self, timeout: Option<Duration>) -> bool {
        let start = Instant::now();
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        while matches!(*state, DiscoveryState::Queued | DiscoveryState::Running) {
            let wait = timeout
                .map(|v| v.saturating_sub(start.elapsed()))
                .unwrap_or(Duration::from_secs(60));
            if wait.is_zero() {
                return false;
            }
            state = self
                .0
                .changed
                .wait_timeout(state, wait.min(Duration::from_secs(60)))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }
    pub fn wait_for_boot_mcp_discovery(
        &self,
        mut on_status: impl FnMut(&str),
        stopped: impl Fn() -> bool,
    ) -> bool {
        let start = Instant::now();
        let mut noticed = false;
        while !stopped() {
            if self.join_mcp_discovery(Some(Duration::from_millis(250))) {
                return !stopped() && self.state() == DiscoveryState::Complete;
            }
            if !noticed && start.elapsed() >= Duration::from_secs(2) {
                noticed = true;
                on_status(&format!(
                    "Waiting for MCP servers to connect: {}",
                    self.servers().collect::<Vec<_>>().join(", ")
                ));
            }
        }
        false
    }
}
/// A single owner takes a queued job exactly once. Dropping a worker releases waiters.
pub struct DiscoveryWorker(BootDiscovery);
impl DiscoveryWorker {
    pub fn job(&self) -> &BootDiscovery {
        &self.0
    }
    pub fn finish(self, ok: bool) -> bool {
        self.0.transition(
            &[DiscoveryState::Running],
            if ok {
                DiscoveryState::Complete
            } else {
                DiscoveryState::Failed
            },
        )
    }
    pub fn discover<H: TransportHost>(
        &mut self,
        manager: &mut MCPManager<H>,
        policy: &mut McpPolicy,
        ctx: &ApprovalContext,
        config: &Value,
    ) -> Result<Vec<String>, String> {
        let name = policy.server();
        if manager.home() != self.0.home()
            || self.0.state() != DiscoveryState::Running
            || self.0 .0.servers.get(name) != Some(&canonical_digest(config))
            || !policy.matches_config(config)
            || !mcp_server_enabled(config)
            || !validate_mcp_server_entry(name, config).is_empty()
        {
            return Err("MCP profile, configuration or discovery generation mismatch".into());
        }
        manager.connect(policy, ctx)?;
        if self.0.discovery_stopped() {
            return Err("discovery interrupted".into());
        }
        let tools = manager.discover(policy, ctx)?;
        if self.0.discovery_stopped() {
            return Err("discovery interrupted".into());
        }
        Ok(tools)
    }
}
impl Drop for DiscoveryWorker {
    fn drop(&mut self) {
        self.0
            .transition(&[DiscoveryState::Running], DiscoveryState::Failed);
    }
}
#[derive(Default)]
pub struct Startup {
    pub filter: ServerFilter,
    jobs: BTreeMap<PathBuf, BootDiscovery>,
    deferred: BTreeMap<PathBuf, Option<Instant>>,
    started: BTreeSet<PathBuf>,
}
impl Startup {
    pub fn queue_boot_mcp_discovery(
        &mut self,
        home: &Path,
        servers: &Value,
    ) -> Result<Option<BootDiscovery>, String> {
        if !home.is_absolute() {
            return Err("absolute MCP home required".into());
        }
        let mut selected = BTreeMap::new();
        for (name, cfg) in servers.as_object().ok_or("expected MCP server map")? {
            if !self.filter.allows(name) || !mcp_server_enabled(cfg) {
                continue;
            }
            if !valid_identifier(name) || !validate_mcp_server_entry(name, cfg).is_empty() {
                return Err("invalid MCP server".into());
            }
            selected.insert(name.clone(), canonical_digest(cfg));
        }
        if let Some(existing) = self.jobs.get(home) {
            if matches!(
                existing.state(),
                DiscoveryState::Queued | DiscoveryState::Running
            ) {
                if existing.0.servers != selected {
                    return Err("MCP discovery configuration changed".into());
                }
                return Ok(Some(existing.clone()));
            }
        }
        if selected.is_empty() {
            return Ok(None);
        }
        let job = BootDiscovery(Arc::new(Work {
            home: home.into(),
            servers: selected,
            state: Mutex::new(DiscoveryState::Queued),
            changed: Condvar::new(),
        }));
        self.jobs.insert(home.into(), job.clone());
        Ok(Some(job))
    }
    pub fn start_boot_mcp_discovery(&mut self, job: &BootDiscovery) -> Option<DiscoveryWorker> {
        if !Arc::ptr_eq(&self.jobs.get(job.home())?.0, &job.0)
            || job.servers().any(|s| !self.filter.allows(s))
            || !job.transition(&[DiscoveryState::Queued], DiscoveryState::Running)
        {
            return None;
        }
        self.started.insert(job.home().into());
        self.deferred.remove(job.home());
        Some(DiscoveryWorker(job.clone()))
    }
    pub fn start_background_mcp_discovery<H: TransportHost>(
        &mut self,
        manager: &MCPManager<H>,
        servers: &Value,
    ) -> Result<Option<DiscoveryWorker>, String> {
        let home = manager.home();
        if self.started.contains(home)
            && (self.mcp_discovery_in_flight(home)
                || discovery_registered_servers(&manager.status())
                    && self.filter.servers_awaiting_connect(manager).is_empty())
        {
            return Ok(None);
        }
        let job = self.queue_boot_mcp_discovery(home, servers)?;
        Ok(job.and_then(|job| self.start_boot_mcp_discovery(&job)))
    }
    pub fn defer_background_mcp_discovery(
        &mut self,
        home: &Path,
        servers: &Value,
        delay: Option<Duration>,
    ) -> Result<bool, String> {
        if self.started.contains(home) || self.deferred.contains_key(home) {
            return Ok(false);
        }
        let deadline = delay
            .map(|v| {
                Instant::now()
                    .checked_add(v)
                    .ok_or("invalid discovery delay")
            })
            .transpose()?;
        if self.queue_boot_mcp_discovery(home, servers)?.is_none() {
            return Ok(false);
        }
        self.deferred.insert(home.into(), deadline);
        Ok(true)
    }
    pub fn start_deferred_mcp_discovery_now(&mut self, home: &Path) -> Option<DiscoveryWorker> {
        self.deferred.remove(home)?;
        let job = self.jobs.get(home)?.clone();
        self.start_boot_mcp_discovery(&job)
    }
    pub fn poll_deferred(&mut self, now: Instant) -> Vec<DiscoveryWorker> {
        let ready: Vec<_> = self
            .deferred
            .iter()
            .filter(|(_, d)| d.is_some_and(|t| t <= now))
            .map(|(p, _)| p.clone())
            .collect();
        ready
            .into_iter()
            .filter_map(|p| self.start_deferred_mcp_discovery_now(&p))
            .collect()
    }
    pub fn mcp_discovery_in_flight(&self, home: &Path) -> bool {
        self.jobs
            .get(home)
            .is_some_and(|j| j.state() == DiscoveryState::Running)
    }
    pub fn drop_boot_mcp_discovery(&mut self, job: &BootDiscovery) {
        if self
            .jobs
            .get(job.home())
            .is_some_and(|j| Arc::ptr_eq(&j.0, &job.0))
            && job.state() == DiscoveryState::Queued
        {
            self.stop_boot_mcp_discovery(job.home());
        }
    }
    pub fn stop_boot_mcp_discovery(&mut self, home: &Path) {
        self.deferred.remove(home);
        self.started.remove(home);
        if let Some(job) = self.jobs.remove(home) {
            job.transition(
                &[DiscoveryState::Queued, DiscoveryState::Running],
                DiscoveryState::Interrupted,
            );
        }
    }
    pub fn interrupt_boot_mcp_discovery(&mut self) {
        for key in self.jobs.keys().cloned().collect::<Vec<_>>() {
            self.stop_boot_mcp_discovery(&key)
        }
    }
}
crate::hermes_cli::config::readers! {
    RawConfig {
        mcp_servers,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        connected,
        status,
    }
}

pub const WAIT_NOTICE_AFTER_S: f64 = 2.0;

crate::native::inputs::required! {
    RawConfig {
        mcp_servers,
    }
    Row {
        name,
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Names {
        all ["all"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        connected_or_status ["connected", "status"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    RawConfig {
        mcp_servers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn filter_timeout_and_lifecycle() {
        let mut startup = Startup::default();
        let home = std::env::temp_dir().join("first");
        let servers = json!({"one":{"command":"demo"},"two":{"command":"demo"}});
        startup.filter.set_mcp_server_filter(&json!(["one,extra"]));
        let first = startup
            .queue_boot_mcp_discovery(&home, &servers)
            .unwrap()
            .unwrap();
        assert_eq!(first.servers().collect::<Vec<_>>(), vec!["one"]);
        let worker = startup.start_boot_mcp_discovery(&first).unwrap();
        assert!(startup.start_boot_mcp_discovery(&first).is_none());
        assert!(!first.join_mcp_discovery(Some(Duration::ZERO)));
        startup.stop_boot_mcp_discovery(&home);
        let next = startup
            .queue_boot_mcp_discovery(&home, &servers)
            .unwrap()
            .unwrap();
        assert!(!worker.finish(true));
        assert!(first.discovery_stopped());
        assert!(startup
            .start_boot_mcp_discovery(&next)
            .unwrap()
            .finish(true));
        assert!(next.wait_for_boot_mcp_discovery(|_| panic!(), || false));
        assert_eq!(
            resolve_discovery_timeout(&Value::Null, None, true),
            Duration::from_secs(15)
        );
    }
    #[test]
    fn deferred_is_explicit_and_cancel_safe() {
        let home = std::env::temp_dir().join("deferred");
        let mut q = Startup::default();
        let servers = json!({"example":{"command":"demo"}});
        assert!(q
            .defer_background_mcp_discovery(&home, &servers, None)
            .unwrap());
        assert!(q.poll_deferred(Instant::now()).is_empty());
        let worker = q.start_deferred_mcp_discovery_now(&home).unwrap();
        assert!(q.start_deferred_mcp_discovery_now(&home).is_none());
        q.interrupt_boot_mcp_discovery();
        assert!(worker.job().discovery_stopped());
    }
}
