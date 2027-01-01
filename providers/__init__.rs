//! Explicit, profile-local provider registry with atomic replacement.
//! No package discovery, process spawning or credential access.
use super::base::hostname;
pub use super::base::ProviderProfile;
pub use super::model::{ApiEndpoint, ExternalProcess, ModelProvider};
use std::collections::{BTreeMap, BTreeSet};

pub const ADOPTED_PROVIDERS: &[&str] = &[
    "anthropic",
    "azure-foundry",
    "bedrock",
    "custom",
    "openai-codex",
    "openrouter",
    "vertex",
];
#[derive(Clone, Default)]
struct Layer {
    profiles: Vec<ProviderProfile>,
    aliases: BTreeMap<String, String>,
}
impl Layer {
    fn get(&self, name: &str) -> Option<&ProviderProfile> {
        self.profiles.iter().find(|p| p.name() == name)
    }
    fn insert(&mut self, profile: ProviderProfile) -> Result<(), String> {
        let name = profile.name();
        if !ADOPTED_PROVIDERS.contains(&name) {
            return Err("unsupported provider".into());
        }
        let mut aliases = BTreeSet::new();
        for alias in profile.aliases() {
            let key = alias.trim().to_ascii_lowercase();
            if key == name {
                continue;
            }
            if key.is_empty()
                || key.starts_with("custom:")
                || ADOPTED_PROVIDERS.contains(&key.as_str())
                || self.aliases.get(&key).is_some_and(|owner| owner != name)
            {
                return Err(format!("ambiguous provider alias {key}"));
            }
            aliases.insert(key);
        }
        self.aliases.retain(|_, v| v != name);
        for alias in aliases {
            self.aliases.insert(alias, name.to_owned());
        }
        if let Some(i) = self.profiles.iter().position(|p| p.name() == name) {
            self.profiles[i] = profile
        } else {
            self.profiles.push(profile)
        }
        Ok(())
    }
}
#[derive(Clone, Default)]
pub struct Registry {
    home: String,
    generation: u64,
    bundled: Layer,
    shared: Layer,
    local: Layer,
    sources: BTreeMap<String, String>,
    named_custom: BTreeSet<String>,
    safe_worker: bool,
}
impl Registry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn for_home(home: &str, safe_worker: bool) -> Self {
        Self {
            home: home.into(),
            safe_worker,
            ..Self::default()
        }
    }
    pub fn registry_generation(&self) -> u64 {
        self.generation
    }
    pub fn bound_registry_key(&self) -> (&str, u64) {
        (&self.home, self.generation)
    }
    fn changed(&mut self) {
        self.generation = self.generation.saturating_add(1)
    }
    pub fn register_provider(&mut self, profile: ProviderProfile) -> Result<(), String> {
        if self.safe_worker {
            return Err("only bundled profiles permitted".into());
        }
        let name = profile.name().to_owned();
        self.shared.insert(profile)?;
        self.sources.insert(name, "runtime".into());
        self.changed();
        Ok(())
    }
    pub fn register_bundled(
        &mut self,
        profiles: impl IntoIterator<Item = ProviderProfile>,
    ) -> Result<(), String> {
        let mut staged = self.clone();
        for profile in profiles {
            let name = profile.name().to_owned();
            staged.bundled.insert(profile.clone())?;
            staged.shared.insert(profile)?;
            staged.sources.insert(name, "bundled".into());
        }
        staged.changed();
        *self = staged;
        Ok(())
    }
    pub(crate) fn replace_local(
        &mut self,
        profiles: impl IntoIterator<Item = ProviderProfile>,
    ) -> Result<(), String> {
        if self.safe_worker {
            return Err("local profiles disabled".into());
        }
        let mut next = Layer::default();
        for profile in profiles {
            next.insert(profile)?
        }
        self.local = next;
        self.changed();
        Ok(())
    }
    pub fn set_named_custom(&mut self, names: impl IntoIterator<Item = String>) {
        if self.safe_worker {
            return;
        }
        self.named_custom = names
            .into_iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        self.changed()
    }
    pub fn bundled_profile(&self, name: &str) -> Option<&ProviderProfile> {
        self.bundled.get(name)
    }
    pub fn bundled_profiles(&self) -> &[ProviderProfile] {
        &self.bundled.profiles
    }
    pub fn bound_profile_resolver(
        &self,
        name: &str,
    ) -> (Option<&ProviderProfile>, Option<&ProviderProfile>) {
        let shared = self
            .shared
            .aliases
            .get(name)
            .map(String::as_str)
            .unwrap_or(name);
        let local = self
            .local
            .aliases
            .get(name)
            .map(String::as_str)
            .unwrap_or(shared);
        (self.local.get(local), self.shared.get(shared))
    }
    pub fn get_provider_profile(&self, name: &str) -> Option<&ProviderProfile> {
        let key = name.trim().to_ascii_lowercase();
        let (local, shared) = self.bound_profile_resolver(&key);
        if let Some(p) = local.or(shared) {
            return Some(p);
        }
        if key
            .strip_prefix("custom:")
            .is_some_and(|s| !s.trim().is_empty())
            || self.named_custom.contains(&key)
        {
            return self
                .local
                .get("custom")
                .or_else(|| self.shared.get("custom"));
        }
        None
    }
    pub fn provider_source(&self, name: &str) -> Option<&str> {
        let p = self.get_provider_profile(name)?;
        if self.local.get(p.name()).is_some() {
            Some("user")
        } else {
            self.sources.get(p.name()).map(String::as_str)
        }
    }
    pub fn list_providers(&self) -> Vec<&ProviderProfile> {
        self.shared
            .profiles
            .iter()
            .filter(|p| self.local.get(p.name()).is_none())
            .chain(&self.local.profiles)
            .collect()
    }
    pub fn unlisted_provider_names(&self, configured: impl Fn(&str) -> bool) -> BTreeSet<String> {
        self.list_providers()
            .into_iter()
            .filter(|p| !p.listed(configured(p.name())))
            .map(|p| p.name().to_owned())
            .collect()
    }
    pub fn routed_model_rejects_vision_tool_messages(&self, provider: &str, model: &str) -> bool {
        let Some(p) = self.get_provider_profile(provider) else {
            return false;
        };
        if p.as_mapping()["supports_vision_tool_messages"] == false {
            return true;
        }
        p.as_mapping()["aggregator"] == true
            && model
                .split_once('/')
                .and_then(|(vendor, _)| self.get_provider_profile(vendor))
                .is_some_and(|v| v.as_mapping()["supports_vision_tool_messages"] == false)
    }
    pub fn profile_for_host(&self, url: &str, metadata: bool) -> Option<&ProviderProfile> {
        let host = hostname(url)?;
        self.list_providers().into_iter().find(|p| {
            let claims = |s: &str| {
                let domain = s.trim().trim_end_matches('.').to_ascii_lowercase();
                !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")))
            };
            p.strings("hostnames").any(claims)
                || (metadata && p.strings("metadata_hostnames").any(claims))
        })
    }
}

/// Hold separate snapshots even when a restricted worker shares a profile name.
/// Dropping a profile invalidates both views. Failed loads publish nothing.
#[derive(Default)]
pub struct Registries {
    snapshots: BTreeMap<(String, bool), Registry>,
    generation: u64,
}
impl Registries {
    pub fn get(&self, home: &str, restricted: bool) -> Option<&Registry> {
        self.snapshots.get(&(home.to_owned(), restricted))
    }
    pub fn forget_home(&mut self, home: &str) {
        self.snapshots.retain(|(key, _), _| key != home);
    }
    pub fn refresh(
        &mut self,
        home: &str,
        restricted: bool,
        build: impl FnOnce(&mut Registry) -> Result<(), String>,
    ) -> Result<&Registry, String> {
        if home.trim().is_empty() || home.trim() != home || home.chars().any(char::is_control) {
            return Err("invalid provider home".into());
        }
        let mut staged = Registry::for_home(home, restricted);
        build(&mut staged)?;
        if staged.home != home || staged.safe_worker != restricted {
            return Err("mismatched provider scope".into());
        }
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or("registry generation exhausted")?;
        staged.generation = self.generation;
        let key = (home.to_string(), restricted);
        self.snapshots.insert(key.clone(), staged);
        Ok(&self.snapshots[&key])
    }
}

pub const REGISTRY_GENERATION: usize = 0;
pub const DISCOVERY_WAIT_S: f64 = 30.0;
pub const PLUGIN_DIR_STAMP_TTL_SECONDS: f64 = 1.0;
