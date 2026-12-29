//! CLI platform choices from the active profile's Gateway registry.
use crate::gateway::platform_registry::{core_ships_platform, PlatformRegistry};

pub const PLATFORMS: [&str; 5] = ["slack", "a2a", "teams", "google_chat", "line"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformInfo {
    pub name: String,
    pub label: String,
    pub default_toolset: String,
}

pub fn adopted(name: &str) -> bool {
    PLATFORMS.contains(&name) && core_ships_platform(name)
}

pub fn platform_label(
    registry: &PlatformRegistry,
    scope: Option<&str>,
    key: &str,
    default: &str,
) -> String {
    if key == "slack" {
        return "💼 Slack".into();
    }
    let Some(entry) = registry.get(scope, key).filter(|_| adopted(key)) else {
        return default.to_owned();
    };
    match entry.metadata["emoji"].as_str().filter(|s| !s.is_empty()) {
        Some(emoji) => format!("{emoji}  {}", entry.label),
        None => entry.label.clone(),
    }
}

pub fn get_all_platforms(registry: &PlatformRegistry, scope: Option<&str>) -> Vec<PlatformInfo> {
    PLATFORMS
        .into_iter()
        .filter(|name| *name == "slack" || registry.get(scope, name).is_some())
        .map(|name| PlatformInfo {
            name: name.into(),
            label: platform_label(registry, scope, name, name),
            default_toolset: format!("amateras-{}", name.replace('_', "-")),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_api_is_not_an_external_platform() {
        let registry = PlatformRegistry::bundled();
        let entries = get_all_platforms(&registry, None);
        assert_eq!(entries.len(), 5);
        assert_eq!(entries[0].default_toolset, "amateras-slack");
        let groups = crate::tools::toolsets::Toolsets::builtin();
        assert!(entries
            .iter()
            .all(|p| groups.get_toolset(&p.default_toolset).is_some()));
        assert_eq!(
            platform_label(&registry, None, "api_server", "hidden"),
            "hidden"
        );
    }
}
