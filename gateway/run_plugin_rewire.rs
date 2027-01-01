//! Explicit native handler ownership. No dynamic loading or automatic connection.
use super::{
    platform_adapter::PlatformAdapter,
    run_adapters::{AdapterLifecycle, Ticket},
    run_adapters_recovery::AdapterKey,
    run_mcp_startup::DiscoveryQueue,
    run_plugin_platforms::PluginPlatforms,
    session_authorities::SessionAuthorities,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, PartialEq, Eq)]
pub struct Factory {
    pub plugin: String,
    pub name: String,
    pub revision: u64,
}
pub enum Refusal {
    FrozenRouter,
    Failed,
}
/// The host installs only registered native factories. On failure it must undo
/// all partial changes. Cleanup tokens refer to one exact handler installation.
pub trait NativeHandlers {
    type Token;
    fn install(
        &mut self,
        adapter: &mut dyn PlatformAdapter,
        factory: &Factory,
    ) -> Result<Self::Token, Refusal>;
    fn retire(
        &mut self,
        adapter: &mut dyn PlatformAdapter,
        token: &Self::Token,
    ) -> Result<(), Refusal>;
}
struct Wiring<T> {
    generation: u64,
    factory: Factory,
    token: T,
}
pub struct PluginRewire<T> {
    handlers: BTreeMap<AdapterKey, Vec<Wiring<T>>>,
    subscribed: bool,
    pending: BTreeSet<(String, String)>,
}
impl<T> Default for PluginRewire<T> {
    fn default() -> Self {
        Self {
            handlers: BTreeMap::new(),
            subscribed: false,
            pending: BTreeSet::new(),
        }
    }
}
impl<T> PluginRewire<T> {
    pub fn subscribe(&mut self) {
        self.subscribed = true;
    }
    pub fn unsubscribe(&mut self) {
        self.subscribed = false;
        self.pending.clear();
    }
    pub fn on_reloaded(&mut self, profile: &str, plugin: &str) {
        if self.subscribed && !profile.trim().is_empty() && !plugin.trim().is_empty() {
            self.pending.insert((profile.into(), plugin.into()));
        }
    }
    pub fn take_pending(&mut self) -> BTreeSet<(String, String)> {
        std::mem::take(&mut self.pending)
    }
    pub fn wire_platform_handlers(
        &mut self,
        adapters: &mut AdapterLifecycle,
        ticket: &Ticket,
        scope: &PluginPlatforms,
        factories: &[Factory],
        host: &mut impl NativeHandlers<Token = T>,
    ) -> Result<Value, &'static str> {
        let key = ticket.key();
        if !scope.owned.contains(key.platform()) || scope.plugin.trim().is_empty() {
            return Err("unowned platform");
        }
        let mut names = BTreeSet::new();
        for f in factories {
            if f.plugin != scope.plugin
                || f.name.trim().is_empty()
                || f.revision == 0
                || !names.insert(f.name.as_str())
            {
                return Err("invalid handler snapshot");
            }
        }
        let adapter = adapters.active(ticket).ok_or("stale adapter")?.as_mut();
        let wired = self.handlers.entry(key.clone()).or_default();
        // Never detach an old adapter's callbacks from a replacement instance.
        wired.retain(|w| w.generation == ticket.generation());
        let mut removed = vec![];
        let mut installed = vec![];
        let mut restart = vec![];
        let mut failed = vec![];
        for i in (0..wired.len()).rev() {
            let current = &wired[i];
            if current.factory.plugin != scope.plugin || factories.contains(&current.factory) {
                continue;
            }
            match host.retire(adapter, &current.token) {
                Ok(()) => removed.push(wired.remove(i).factory.name),
                Err(Refusal::FrozenRouter) => restart.push(current.factory.name.clone()),
                Err(Refusal::Failed) => failed.push(current.factory.name.clone()),
            }
        }
        for f in factories {
            if wired
                .iter()
                .any(|w| w.factory.plugin == f.plugin && w.factory.name == f.name)
            {
                continue;
            }
            match host.install(adapter, f) {
                Ok(token) => {
                    installed.push(f.name.clone());
                    wired.push(Wiring {
                        generation: ticket.generation(),
                        factory: f.clone(),
                        token,
                    });
                }
                Err(Refusal::FrozenRouter) => restart.push(f.name.clone()),
                Err(Refusal::Failed) => failed.push(f.name.clone()),
            }
        }
        Ok(
            json!({"installed":installed,"removed":removed,"restart_required":restart,"failed":failed}),
        )
    }
    /// Called after an adapter has completed teardown, including native callbacks.
    pub fn forget(&mut self, ticket: &Ticket) {
        if let Some(rows) = self.handlers.get_mut(ticket.key()) {
            rows.retain(|w| w.generation != ticket.generation());
            if rows.is_empty() {
                self.handlers.remove(ticket.key());
            }
        }
    }
}
pub fn snapshot_platform_factories(
    profile: &str,
    adapters: &AdapterLifecycle,
) -> BTreeMap<String, u64> {
    adapters
        .tickets()
        .into_iter()
        .filter(|t| t.key().profile() == profile && adapters.is_live(t.key()))
        .map(|t| (t.key().platform().to_owned(), t.generation()))
        .collect()
}
pub fn settle_platforms(
    profile: &str,
    before: &BTreeMap<String, u64>,
    adapters: &AdapterLifecycle,
    pending: bool,
) -> Value {
    let after = snapshot_platform_factories(profile, adapters);
    let restarted: Vec<_> = after
        .iter()
        .filter(|(name, g)| before.get(*name).is_some_and(|v| v != *g))
        .map(|(name, _)| name)
        .collect();
    json!({"adapters_rewired":after.len(),"platforms_restarted":restarted,"platforms_pending":pending})
}
pub fn reconcile_plugin_mcp_servers<T>(
    profile: &str,
    owners: &SessionAuthorities<T>,
    retiring: impl Fn(&T) -> bool,
    queue: &mut DiscoveryQueue,
) -> Result<usize, &'static str> {
    let served = owners.local_bots(&retiring);
    let owner = served
        .iter()
        .find(|p| p.name == profile && !p.retiring && p.problem.is_none())
        .ok_or("profile unavailable")?;
    owners
        .require(&owner.home)
        .map_err(|_| "profile unavailable")?;
    queue.cancel(&owner.home);
    queue.queue_selected(owners, retiring, Some(profile))
}

crate::native::inputs::fields! {
    Params {
        home,
    }
}

pub const MCP_CONNECT_WAIT_S: f64 = 10.0;
pub const PLATFORM_SETTLE_WAIT_S: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        pending,
    }
}

crate::native::inputs::required! {
    Result {
        added,
        removed,
    }
}
