//! Evidence for platform discovery, never permission to start a service.
use super::platform_registry::{core_ships_platform, PlatformEntry, PlatformRegistry};
use serde_json::Value;
use std::collections::BTreeSet;
pub fn yaml_block_names(config: &Value) -> BTreeSet<String> {
    [
        config,
        &config["platforms"],
        &config["gateway"],
        &config["gateway"]["platforms"],
    ]
    .into_iter()
    .filter_map(Value::as_object)
    .flat_map(|m| m.iter())
    .filter(|(_, v)| v.is_object())
    .map(|(k, _)| k.to_ascii_lowercase())
    .collect()
}
fn matches(name: &str, candidates: &BTreeSet<String>) -> bool {
    let prefix = format!("{name}_");
    candidates.contains(name) || candidates.iter().any(|s| s.starts_with(&prefix))
}
#[derive(Default)]
pub struct ActivationEvidence {
    blocks: BTreeSet<String>,
    env: BTreeSet<String>,
    pools: BTreeSet<String>,
}
impl ActivationEvidence {
    pub fn new(
        yaml: &Value,
        legacy: &Value,
        platform_names: &[String],
        credential_pool_names: &[String],
    ) -> Self {
        let mut blocks = yaml_block_names(yaml);
        blocks.extend(platform_names.iter().map(|s| s.to_ascii_lowercase()));
        if let Some(m) = legacy["platforms"].as_object() {
            blocks.extend(m.keys().map(|s| s.to_ascii_lowercase()));
        }
        Self {
            blocks,
            env: BTreeSet::new(),
            pools: credential_pool_names
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect(),
        }
    }
    /// The caller supplies only the names of nonempty variables in the active profile.
    pub fn add_env_names<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) {
        self.env.extend(
            names
                .into_iter()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_uppercase),
        );
    }
    pub fn has_evidence(&self, registry: &PlatformRegistry, name: &str) -> bool {
        if !core_ships_platform(name) {
            return false;
        }
        let name = name.trim().to_ascii_lowercase();
        if matches(&name, &self.blocks) || matches(&name, &self.pools) {
            return true;
        }
        let prefix = format!("{}_", name.replace('-', "_").to_ascii_uppercase());
        self.env.iter().any(|e| e.starts_with(&prefix))
            || registry
                .activation_env(&name)
                .is_some_and(|names| !names.is_disjoint(&self.env))
    }
}
pub fn activation_predicate<'a>(
    registry: &'a PlatformRegistry,
    evidence: &'a ActivationEvidence,
) -> impl Fn(&str) -> bool + 'a {
    move |name| evidence.has_evidence(registry, name)
}
pub fn configured_plugin_entries<'a>(
    registry: &'a PlatformRegistry,
    scope: Option<&str>,
    evidence: &ActivationEvidence,
) -> Vec<&'a PlatformEntry> {
    registry
        .configured_load(scope, activation_predicate(registry, evidence))
        .0
        .into_iter()
        .filter(|e| e.plugin())
        .collect()
}

crate::hermes_cli::config::readers! {
    YamlCfg {
        gateway,
        platforms,
    }
}

crate::native::inputs::required! {
    YamlCfg {
        gateway,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Gateway {
        platforms,
    }
    YamlCfg {
        gateway,
        platforms,
    }
}
