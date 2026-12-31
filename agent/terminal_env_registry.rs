//! Explicit profile-local registrations. No ambient active profile or plugin discovery.
use super::terminal_env_provider::filter_environment;
use crate::terminal_backends::{
    backends::{BackendRegistry, Environment, SessionRequest},
    environment_session_env::SessionEnv,
    plugin::Provider,
    streams::TerminalResult,
    terminal_scope::TerminalScope,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy)]
pub enum Flag {
    Remote,
    Container,
    Streams,
    Hosted,
    Isolated,
}
#[derive(Default)]
pub struct ProfileRegistries {
    profiles: BTreeMap<PathBuf, BackendRegistry>,
}
impl ProfileRegistries {
    pub fn install(&mut self, home: &Path, registry: BackendRegistry) -> TerminalResult<()> {
        if !home.is_absolute()
            || home.components().any(|c| c == Component::ParentDir)
            || home.to_str().is_none()
        {
            return Err("invalid terminal profile key");
        }
        if self.profiles.contains_key(home) {
            return Err("terminal profile already registered");
        }
        self.profiles.insert(home.into(), registry);
        Ok(())
    }
    pub fn remove(&mut self, home: &Path) -> Option<BackendRegistry> {
        self.profiles.remove(home)
    }
    pub fn registry(&self, home: &Path) -> TerminalResult<&BackendRegistry> {
        self.profiles
            .get(home)
            .ok_or("unregistered terminal profile")
    }
    pub fn register_plugin(
        &mut self,
        home: &Path,
        provider: Arc<dyn Provider>,
    ) -> TerminalResult<()> {
        self.profiles
            .get_mut(home)
            .ok_or("unregistered terminal profile")?
            .register_terminal_environment_provider(provider)
    }
    pub fn plugin_backend_names(&self, home: &Path) -> Vec<String> {
        self.registry(home)
            .map(BackendRegistry::plugin_names)
            .unwrap_or_default()
    }
    /// For display only. Actual execution revalidates the provider and scope.
    pub fn provider_flag(&self, home: &Path, name: &str, flag: Flag, default: bool) -> bool {
        let Ok(c) = self
            .registry(home)
            .and_then(|r| r.capabilities(&name.trim().to_ascii_lowercase()))
        else {
            return default;
        };
        match flag {
            Flag::Remote => c.is_remote,
            Flag::Container => c.is_container,
            Flag::Streams => c.supports_streams,
            Flag::Hosted => c.serves_hosted_scopes,
            Flag::Isolated => c.session_isolated_when_nonpersistent,
        }
    }
    pub fn strip_env_keys(&self) -> BTreeSet<String> {
        self.profiles
            .values()
            .flat_map(BackendRegistry::stripped_env_keys)
            .collect()
    }
    pub fn open(
        &self,
        profile: &TerminalScope,
        task: &str,
        mut request: SessionRequest,
    ) -> TerminalResult<Environment> {
        let registry = self.registry(profile.home())?;
        request.environment = SessionEnv::new(&filter_environment(
            request.environment.values(),
            &self.strip_env_keys(),
        ))?;
        registry.create_prepared(registry.prepare(profile, task, request)?)
    }
}
