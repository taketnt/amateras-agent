//! Explicit declarations only. Loading code and invoking callbacks belong to the host.
use super::{
    middleware::Middleware,
    platform::{button_data, route_key, Platform},
};
use crate::gateway::platform_registry::PlatformRegistry;
pub use crate::plugins::__init__::{register_model_provider, PluginChoice};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path},
    sync::Arc,
};

pub type Callback = Arc<dyn Fn(&Value) -> Result<Value, String> + Send + Sync>;
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Tool,
    Command,
    CliCommand,
    Rpc,
    Skill,
    IdleTask,
    Provider,
    Model,
    Memory,
    Setup,
    Blueprint,
    Endpoint,
    Surface,
}
#[derive(Clone)]
pub struct Extension {
    pub kind: Kind,
    pub name: String,
    pub metadata: Value,
    pub callback: Option<Callback>,
}
#[derive(Clone, Default)]
pub struct Plugin {
    items: BTreeMap<(Kind, String), Extension>,
    platforms: BTreeMap<String, Platform>,
    subscriptions: Vec<(String, bool, Callback)>,
    wrappers: Vec<(Middleware, Callback)>,
}
fn identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.as_bytes()[0].is_ascii_digit()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
type Check = Result<(), &'static str>;
impl Plugin {
    fn insert(&mut self, item: Extension) -> Check {
        let key = (item.kind.clone(), item.name.clone());
        if self.items.contains_key(&key) {
            return Err("duplicate declaration");
        }
        self.items.insert(key, item);
        Ok(())
    }
    pub fn add(&mut self, item: Extension) -> Check {
        let name = &item.name;
        let valid = match item.kind {
            Kind::Endpoint => false,
            Kind::Rpc => name.split('.').all(identifier),
            Kind::CliCommand => name.split(' ').all(identifier),
            Kind::Setup | Kind::Memory => name == "default",
            Kind::Blueprint => identifier(name) && name.to_ascii_lowercase() == *name,
            _ => identifier(name),
        };
        if !valid {
            return Err("invalid extension name");
        }
        if item.kind == Kind::Skill {
            let path = Path::new(
                item.metadata["path"]
                    .as_str()
                    .ok_or("skill path required")?,
            );
            if path.as_os_str().is_empty()
                || path
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
            {
                return Err("invalid skill path");
            }
        }
        if item.kind == Kind::Tool {
            if item.metadata["summary"]
                .as_str()
                .is_some_and(|s| s.contains(['\n', '\r']))
            {
                return Err("invalid summary");
            }
            if let Some(env) = item.metadata.get("requires_env") {
                if !env.as_array().is_some_and(|a| {
                    a.iter()
                        .all(|v| v.as_str().is_some_and(super::platform::env_name))
                }) {
                    return Err("invalid tool env");
                }
            }
        }
        if !matches!(item.kind, Kind::Skill | Kind::Blueprint) && item.callback.is_none() {
            return Err("missing callback");
        }
        self.insert(item)
    }
    pub fn platform(&mut self, p: Platform) -> Check {
        let name = p.checked_entry()?.name;
        if self.platforms.contains_key(&name) {
            return Err("duplicate platform");
        }
        self.platforms.insert(name, p);
        Ok(())
    }
    pub fn register_platforms(
        &self,
        registry: &mut PlatformRegistry,
        profile: &str,
    ) -> Result<(), String> {
        if profile.trim().is_empty() {
            return Err("missing profile".into());
        }
        let entries = self
            .platforms
            .values()
            .map(Platform::checked_entry)
            .collect::<Result<Vec<_>, _>>()?;
        let mut snapshots = vec![];
        for entry in entries {
            snapshots.push(registry.snapshot_registration(Some(profile), &entry.name));
            if let Err(e) = registry.register(Some(profile), entry) {
                for s in snapshots.into_iter().rev() {
                    registry.restore_registration(s);
                }
                return Err(e);
            }
        }
        Ok(())
    }
    pub fn button(&mut self, prefix: &str, callback: Callback) -> Check {
        button_data(prefix, "")?;
        self.insert(Extension {
            kind: Kind::Endpoint,
            name: format!("button:{prefix}"),
            metadata: json!({}),
            callback: Some(callback),
        })
    }
    pub fn http_route(&mut self, method: &str, path: &str, callback: Callback) -> Check {
        self.insert(Extension {
            kind: Kind::Endpoint,
            name: route_key(method, path)?,
            metadata: json!({}),
            callback: Some(callback),
        })
    }
    pub fn on(&mut self, hook: &str, hold_stream: bool, cb: Callback) -> Check {
        if hook.trim().is_empty() || hold_stream && hook != "model.output" {
            return Err("invalid hook");
        }
        if self
            .subscriptions
            .iter()
            .any(|(h, _, f)| h == hook && Arc::ptr_eq(f, &cb))
        {
            return Err("duplicate hook");
        }
        self.subscriptions.push((hook.into(), hold_stream, cb));
        Ok(())
    }
    pub fn middleware(&mut self, target: Middleware, cb: Callback) -> Check {
        if self
            .wrappers
            .iter()
            .any(|(t, f)| *t == target && Arc::ptr_eq(f, &cb))
        {
            return Err("duplicate middleware");
        }
        self.wrappers.push((target, cb));
        Ok(())
    }
    pub fn owns(&self, callback: &Callback) -> bool {
        self.items
            .values()
            .filter_map(|i| i.callback.as_ref())
            .any(|f| Arc::ptr_eq(f, callback))
            || self
                .subscriptions
                .iter()
                .any(|(_, _, f)| Arc::ptr_eq(f, callback))
            || self.wrappers.iter().any(|(_, f)| Arc::ptr_eq(f, callback))
    }
    pub fn include(&mut self, group: &Plugin) -> Check {
        let mut staged = self.clone();
        for item in group.items.values() {
            if item.kind == Kind::Setup {
                return Err("group may not have setup");
            }
            staged.insert(item.clone())?;
        }
        for p in group.platforms.values() {
            staged.platform(p.clone())?;
        }
        for (h, hold, cb) in &group.subscriptions {
            staged.on(h, *hold, cb.clone())?;
        }
        for (target, cb) in &group.wrappers {
            staged.middleware(*target, cb.clone())?;
        }
        *self = staged;
        Ok(())
    }
    pub fn extensions(&self) -> impl Iterator<Item = &Extension> {
        self.items.values()
    }
    pub fn subscriptions(&self) -> &[(String, bool, Callback)] {
        &self.subscriptions
    }
    pub fn wrappers(&self) -> &[(Middleware, Callback)] {
        &self.wrappers
    }
    pub fn declarations(&self) -> Value {
        let tools = self
            .items
            .values()
            .filter(|e| e.kind == Kind::Tool)
            .map(|e| &e.name)
            .collect::<Vec<_>>();
        let hooks = self
            .subscriptions
            .iter()
            .map(|s| &s.0)
            .collect::<BTreeSet<_>>();
        let middleware = self
            .wrappers
            .iter()
            .map(|w| w.0.name())
            .collect::<BTreeSet<_>>();
        json!({"provides_tools":tools,"provides_middleware":middleware,"provides_hooks":hooks})
    }
}
