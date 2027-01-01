//! Memory providers are explicitly registered by the active profile host.
//! Discovery reads registered metadata only. No plugin source is executed.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
pub const ENTRY_POINTS_GROUP: &str = "amateras_agent.memory_providers";
pub const PROJECT_PLUGIN_FLAG: &str = "AMATERAS_ENABLE_PROJECT_PLUGINS";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Bundled,
    User,
    Project,
    EntryPoint,
}
#[derive(Clone, Debug)]
pub struct ProviderSpec {
    pub name: String,
    pub description: String,
    pub source: Source,
    pub directory: Option<PathBuf>,
    pub available: bool,
    pub has_cli: bool,
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['.', '_'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub fn project_plugins_dir(project: &Path, enabled: bool) -> Option<PathBuf> {
    if !enabled {
        return None;
    }
    let root = project.canonicalize().ok()?;
    let path = root.join(".amateras").join("plugins");
    (path.is_dir() && path.canonicalize().ok()? == path).then_some(path)
}
pub fn active_memory_provider(config: &Value) -> Option<&str> {
    config["memory"]["provider"]
        .as_str()
        .map(str::trim)
        .filter(|n| valid_name(n))
}
pub struct ProviderRegistry {
    profile: String,
    project_enabled: bool,
    active: Option<String>,
    providers: BTreeMap<String, ProviderSpec>,
    disabled: BTreeSet<String>,
    skills: BTreeMap<String, PathBuf>,
}
impl ProviderRegistry {
    pub fn new(profile: &str, project_enabled: bool) -> Self {
        Self {
            profile: profile.to_owned(),
            project_enabled,
            active: None,
            providers: BTreeMap::new(),
            disabled: BTreeSet::new(),
            skills: BTreeMap::new(),
        }
    }
    pub fn register(&mut self, spec: ProviderSpec) -> Result<bool, &'static str> {
        if !valid_name(&spec.name) {
            return Err("invalid memory provider name");
        }
        if spec.source == Source::Project && !self.project_enabled {
            return Ok(false);
        }
        if spec.source != Source::EntryPoint
            && spec
                .directory
                .as_deref()
                .and_then(Path::file_name)
                .and_then(|n| n.to_str())
                != Some(spec.name.as_str())
        {
            return Err("provider directory mismatch");
        }
        if self
            .providers
            .get(&spec.name)
            .is_some_and(|p| p.source <= spec.source)
        {
            return Ok(false);
        }
        self.providers.insert(spec.name.clone(), spec);
        Ok(true)
    }
    pub fn configure(&mut self, config: &Value) {
        self.active = active_memory_provider(config).map(str::to_owned);
        self.disabled = config["plugins"]["disabled"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    }
    pub fn explicitly_disabled(&self, name: &str) -> bool {
        self.providers.get(name).is_some_and(|p| {
            p.source != Source::Bundled
                && (self.disabled.contains(name)
                    || self.disabled.contains(&format!("memory/{name}")))
        })
    }
    pub fn find_provider_dir(&self, name: &str) -> Option<&Path> {
        self.providers.get(name)?.directory.as_deref()
    }
    pub fn find_provider_entry_point(&self, name: &str) -> Option<&ProviderSpec> {
        self.providers
            .get(name)
            .filter(|p| p.source == Source::EntryPoint)
    }
    pub fn list_memory_provider_names(&self) -> Vec<&str> {
        self.providers.keys().map(String::as_str).collect()
    }
    pub fn discover_memory_providers(&self) -> Vec<(&str, &str, bool)> {
        let mut ordered: Vec<_> = self.providers.values().collect();
        ordered.sort_by_key(|p| p.source);
        ordered
            .into_iter()
            .map(|p| {
                (
                    p.name.as_str(),
                    p.description.as_str(),
                    p.available && !self.explicitly_disabled(&p.name),
                )
            })
            .collect()
    }
    pub fn load_memory_provider<P>(
        &self,
        name: &str,
        host: impl FnOnce(&str, &ProviderSpec) -> Option<P>,
    ) -> Option<P> {
        if self.profile.trim().is_empty()
            || self.active.as_deref() != Some(name)
            || self.explicitly_disabled(name)
        {
            return None;
        }
        let spec = self.providers.get(name).filter(|s| s.available)?;
        host(&self.profile, spec)
    }
    pub fn parked_provider_notice(&self, name: &str) -> Option<String> {
        if !self.explicitly_disabled(name) {
            return None;
        }
        let effect = if self.active.as_deref() == Some(name) {
            " Built-in memory is still available."
        } else {
            ""
        };
        Some(format!(
            "Memory provider '{name}' is disabled in plugins.disabled.{effect}"
        ))
    }
    pub fn active_memory_provider_commands(&self) -> BTreeSet<String> {
        self.active
            .iter()
            .filter(|name| {
                self.providers
                    .get(*name)
                    .is_some_and(|p| p.has_cli && p.available)
                    && !self.explicitly_disabled(name)
            })
            .cloned()
            .collect()
    }
    pub fn discover_plugin_cli_commands(&self) -> Vec<Value> {
        self.active_memory_provider_commands()
            .into_iter()
            .filter_map(|name| {
                let spec = self.providers.get(&name)?;
                let help = if spec.description.is_empty() {
                    format!("Manage {name} memory plugin")
                } else {
                    spec.description.clone()
                };
                Some(json!({"name":name,"help":help,"description":spec.description,"plugin":name}))
            })
            .collect()
    }
    /// Only explicit registrations from the active provider are retained.
    pub fn register_skill(&mut self, provider: &str, name: &str, path: &Path) -> bool {
        if !valid_name(name)
            || self.active.as_deref() != Some(provider)
            || self.explicitly_disabled(provider)
            || !self.providers.get(provider).is_some_and(|p| p.available)
        {
            return false;
        }
        self.skills
            .insert(format!("{provider}:{name}"), path.to_owned());
        true
    }
    pub fn prune_inactive_memory_provider_skills(
        &mut self,
        mut lookup: impl FnMut(&str) -> Option<PathBuf>,
        mut remove: impl FnMut(&str),
    ) {
        let active = self
            .active
            .as_deref()
            .filter(|n| !self.explicitly_disabled(n));
        self.skills.retain(|name, path| {
            if name.split_once(':').map(|p| p.0) == active {
                return true;
            }
            if lookup(name).as_deref() == Some(path.as_path()) {
                remove(name)
            }
            false
        })
    }
    pub fn dispatch_tool<T>(
        &self,
        provider: &str,
        tool: &str,
        caller: &str,
        authorize: impl FnOnce(&str, &str, &str, &str) -> bool,
        handler: impl FnOnce() -> T,
    ) -> Result<T, &'static str> {
        if caller.trim().is_empty()
            || tool.trim().is_empty()
            || self.profile.trim().is_empty()
            || self.active.as_deref() != Some(provider)
            || self.explicitly_disabled(provider)
            || !self.providers.get(provider).is_some_and(|p| p.available)
            || !authorize(&self.profile, provider, caller, tool)
        {
            return Err("memory provider tool refused for caller");
        }
        Ok(handler())
    }
}

crate::hermes_cli::config::readers! {
    Config {
        memory_provider ["memory", "provider"],
    }
}

crate::native::inputs::fields! {
    Kwargs {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Source {
        memory_provider ["MemoryProvider"],
        register_memory_provider ["register_memory_provider"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Recorded {
        reason,
    }
}
