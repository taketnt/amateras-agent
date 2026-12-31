use super::{
    local_env_policy::{child_environment, is_always_strip},
    local_secret_handoff::{valid_env_name, SecretScope},
    terminal_scope::Variables,
};
use serde_json::Value;
use std::collections::BTreeSet;
#[derive(Default)]
pub struct EnvPassthrough {
    allowed: BTreeSet<String>,
}
impl EnvPassthrough {
    pub fn register_env_passthrough(&mut self, name: &str) -> bool {
        valid_env_name(name) && !is_always_strip(name) && self.allowed.insert(name.to_owned())
    }
    pub fn is_env_passthrough(&self, name: &str) -> bool {
        self.allowed.contains(name) && !is_always_strip(name)
    }
    pub fn filter(
        &self,
        source: &Variables,
        config: &Value,
        scope: &SecretScope,
        generation: u64,
    ) -> Variables {
        child_environment(source, config)
            .into_iter()
            .filter(|(key, _)| self.is_env_passthrough(key) && !scope.blocked(key, generation))
            .collect()
    }
}

crate::hermes_cli::config::readers! {
    LoadUserConfigEffective {
        terminal_env_passthrough ["terminal", "env_passthrough"],
    }
}
