//! Profile-scoped metadata. Discovery never connects a transport or installs dependencies.
use super::platform_adapter::{AdapterFactory, PlatformAdapter, PlatformSettings};
use crate::plugins::platforms;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const SUPPORTED: [&str; 6] = ["slack", "a2a", "teams", "google_chat", "line", "api_server"];
pub fn core_ships_platform(name: &str) -> bool {
    SUPPORTED.contains(&name.trim().to_ascii_lowercase().as_str())
}
pub fn bundled_metadata(name: &str) -> Option<Value> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "slack" => platforms::slack::__init__::register(),
        "a2a" => platforms::a2a::__init__::register(),
        "teams" => platforms::teams::__init__::register(),
        "google_chat" => platforms::google_chat::__init__::register(),
        "line" => platforms::line::register(),
        "api_server" => {
            json!({"name":"api_server","label":"Internal API","source":"core","allow_update_command":false})
        }
        _ => return None,
    })
}
#[derive(Clone)]
pub struct PlatformEntry {
    pub name: String,
    pub label: String,
    pub metadata: Value,
    pub factory: Option<AdapterFactory>,
    pub deps_present: bool,
    pub validate_config: Option<fn(&PlatformSettings) -> bool>,
}
impl PlatformEntry {
    pub fn bundled(name: &str) -> Option<Self> {
        let metadata = bundled_metadata(name)?;
        Some(Self {
            name: metadata["name"].as_str()?.into(),
            label: metadata["label"].as_str()?.into(),
            metadata,
            factory: None,
            deps_present: false,
            validate_config: None,
        })
    }
    pub fn plugin(&self) -> bool {
        self.name != "api_server" && self.metadata["source"] != "core"
    }
    pub fn required_env(&self) -> impl Iterator<Item = &str> {
        self.metadata["required_env"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    }
    fn validate(&self) -> Result<(), String> {
        if !SUPPORTED.contains(&self.name.as_str())
            || self.metadata["name"] != self.name.as_str()
            || self.factory.as_ref().is_some_and(|f| f.name != self.name)
        {
            return Err("unsupported platform or mismatched adapter factory".into());
        }
        Ok(())
    }
}
#[derive(Clone)]
enum Registration {
    Loaded(Box<PlatformEntry>),
    Pending,
    Failed,
}
#[derive(Clone)]
pub struct Snapshot {
    key: (Option<String>, String),
    state: Option<Registration>,
}
#[derive(Default)]
pub struct PlatformRegistry {
    registrations: BTreeMap<(Option<String>, String), Registration>,
    activation: BTreeMap<String, BTreeSet<String>>,
}
fn key(scope: Option<&str>, name: &str) -> (Option<String>, String) {
    (scope.map(str::to_string), name.trim().to_ascii_lowercase())
}
impl PlatformRegistry {
    pub fn bundled() -> Self {
        let mut registry = Self::default();
        for name in SUPPORTED {
            if let Some(entry) = PlatformEntry::bundled(name) {
                registry.note_activation_env(name, entry.required_env());
                registry
                    .registrations
                    .insert(key(None, name), Registration::Loaded(Box::new(entry)));
            }
        }
        registry
    }
    pub fn note_activation_env<'a>(&mut self, name: &str, env: impl IntoIterator<Item = &'a str>) {
        if core_ships_platform(name) {
            self.activation
                .entry(name.trim().to_ascii_lowercase())
                .or_default()
                .extend(
                    env.into_iter()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_ascii_uppercase),
                );
        }
    }
    pub fn activation_env(&self, name: &str) -> Option<&BTreeSet<String>> {
        self.activation.get(&name.trim().to_ascii_lowercase())
    }
    fn lookup(&self, scope: Option<&str>, name: &str) -> Option<&Registration> {
        self.registrations
            .get(&key(scope, name))
            .or_else(|| self.registrations.get(&key(None, name)))
    }
    pub fn register(&mut self, scope: Option<&str>, entry: PlatformEntry) -> Result<(), String> {
        entry.validate()?;
        self.registrations.insert(
            key(scope, &entry.name),
            Registration::Loaded(Box::new(entry)),
        );
        Ok(())
    }
    pub fn register_deferred(&mut self, scope: Option<&str>, name: &str) -> Result<(), String> {
        if !core_ships_platform(name) {
            return Err("unsupported platform".into());
        }
        let k = key(scope, name);
        if !matches!(self.registrations.get(&k), Some(Registration::Loaded(_))) {
            self.registrations.insert(k, Registration::Pending);
        }
        Ok(())
    }
    pub fn snapshot_registration(&self, scope: Option<&str>, name: &str) -> Snapshot {
        let key = key(scope, name);
        Snapshot {
            state: self.registrations.get(&key).cloned(),
            key,
        }
    }
    pub fn restore_registration(&mut self, s: Snapshot) {
        match s.state {
            Some(v) => {
                self.registrations.insert(s.key, v);
            }
            None => {
                self.registrations.remove(&s.key);
            }
        }
    }
    pub fn unregister(&mut self, scope: Option<&str>, name: &str) -> bool {
        self.registrations.remove(&key(scope, name)).is_some()
    }
    pub fn mark_failed(&mut self, scope: Option<&str>, name: &str) {
        if let Some(v) = self.registrations.get_mut(&key(scope, name)) {
            if matches!(v, Registration::Pending) {
                *v = Registration::Failed;
            }
        }
    }
    pub fn forget_failed_loads(&mut self, scope: Option<&str>) {
        for ((s, _), r) in &mut self.registrations {
            if s.as_deref() == scope && matches!(r, Registration::Failed) {
                *r = Registration::Pending;
            }
        }
    }
    pub fn get(&self, scope: Option<&str>, name: &str) -> Option<&PlatformEntry> {
        match self.lookup(scope, name)? {
            Registration::Loaded(e) => Some(e),
            _ => None,
        }
    }
    pub fn registered_trait<'a>(
        &'a self,
        scope: Option<&str>,
        name: &str,
        field: &str,
    ) -> Option<&'a Value> {
        self.get(scope, name)?.metadata.get(field)
    }
    pub fn is_registered(&self, scope: Option<&str>, name: &str) -> bool {
        self.lookup(scope, name)
            .is_some_and(|r| !matches!(r, Registration::Failed))
    }
    pub fn registered_names(&self, scope: Option<&str>) -> BTreeSet<String> {
        SUPPORTED
            .iter()
            .filter(|n| self.is_registered(scope, n))
            .map(|s| s.to_string())
            .collect()
    }
    pub fn pending_names(&self, scope: Option<&str>) -> Vec<String> {
        self.registered_names(scope)
            .into_iter()
            .filter(|n| matches!(self.lookup(scope, n), Some(Registration::Pending)))
            .collect()
    }
    pub fn loaded_entries(&self, scope: Option<&str>) -> Vec<&PlatformEntry> {
        SUPPORTED
            .iter()
            .filter_map(|n| self.get(scope, n))
            .collect()
    }
    pub fn required_env_names(&self, scope: Option<&str>) -> BTreeSet<String> {
        self.loaded_entries(scope)
            .into_iter()
            .flat_map(|e| e.required_env())
            .map(str::to_string)
            .collect()
    }
    pub fn configured_load(
        &self,
        scope: Option<&str>,
        wanted: impl Fn(&str) -> bool,
    ) -> (Vec<&PlatformEntry>, bool) {
        let entries = self
            .loaded_entries(scope)
            .into_iter()
            .filter(|e| wanted(&e.name))
            .collect();
        let unresolved = SUPPORTED.iter().any(|n| {
            wanted(n)
                && matches!(
                    self.lookup(scope, n),
                    Some(Registration::Pending | Registration::Failed)
                )
        });
        (entries, unresolved)
    }
    pub fn ensure_deps(&self, scope: Option<&str>, name: &str) -> Option<bool> {
        self.get(scope, name).map(|e| e.deps_present)
    }
    pub fn create_adapter(
        &self,
        scope: Option<&str>,
        name: &str,
        config: &PlatformSettings,
    ) -> Result<Box<dyn PlatformAdapter>, String> {
        let entry = self.get(scope, name).ok_or("platform unavailable")?;
        entry.validate()?;
        if !config.enabled
            || !entry.deps_present
            || entry.validate_config.is_some_and(|f| !f(config))
        {
            return Err("platform configuration not ready".into());
        }
        let factory = entry.factory.as_ref().ok_or("adapter factory not bound")?;
        (factory.create)(config)
    }
}
