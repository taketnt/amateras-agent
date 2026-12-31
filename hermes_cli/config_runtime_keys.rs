//! Secondary key lookup only after schema rejection. The caller supplies
//! the active profile's current manifest winners, never a process-wide cache.
use serde_json::Value;
use std::collections::BTreeSet;

pub const CORE_RUNTIME_KEYS: &[&str] = &[
    "computer_use.backend",
    "dashboard.kanban",
    "agent.personalities",
    "dashboard.sessions",
];

fn covered(key: &str, path: &str) -> bool {
    key == path
        || key
            .strip_prefix(path)
            .is_some_and(|tail| tail.starts_with('.'))
}

fn in_defaults(defaults: &Value, path: &str) -> bool {
    path.split('.')
        .try_fold(defaults, |node, key| node.as_object()?.get(key))
        .is_some()
}

pub struct Manifest<'a> {
    pub active: bool,
    pub compatible: bool,
    pub keys: &'a [String],
}

pub fn plugin_declared_config_keys<'a>(
    defaults: &Value,
    winners: impl IntoIterator<Item = Manifest<'a>>,
    selected_memory: Option<Manifest<'a>>,
) -> BTreeSet<String> {
    winners
        .into_iter()
        .chain(selected_memory)
        .filter(|m| m.active && m.compatible)
        .flat_map(|m| m.keys.iter())
        .filter(|k| {
            k.contains('.')
                && k.split('.').all(|s| !s.trim().is_empty())
                && !in_defaults(defaults, k)
        })
        .cloned()
        .collect()
}

pub fn is_runtime_read_key(
    parts: &[&str],
    selections: &BTreeSet<String>,
    is_preset_field: impl FnOnce(&[&str]) -> bool,
    plugin_keys: impl FnOnce() -> BTreeSet<String>,
) -> bool {
    if parts.is_empty() || parts.iter().any(|s| s.is_empty()) {
        return false;
    }
    let path = parts.join(".");
    is_preset_field(parts)
        || selections.contains(&path)
        || CORE_RUNTIME_KEYS.iter().any(|key| covered(&path, key))
        || plugin_keys().iter().any(|key| covered(&path, key))
}

crate::hermes_cli::config::readers! {
    LoadConfig {
        memory_provider ["memory", "provider"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn manifests_cannot_widen_existing_schema_or_sibling_prefixes() {
        let keys = ["memory.store".into(), "memory".into(), "memory.core".into()];
        let declared = plugin_declared_config_keys(
            &json!({"memory":{"core":null}}),
            [],
            Some(Manifest {
                active: true,
                compatible: true,
                keys: &keys,
            }),
        );
        assert_eq!(declared, BTreeSet::from(["memory.store".into()]));
        let check = |name: &str| {
            is_runtime_read_key(
                &["memory", name, "value"],
                &BTreeSet::new(),
                |_| false,
                || declared.clone(),
            )
        };
        assert!(check("store"));
        assert!(!check("stored"));
        assert!(is_runtime_read_key(
            &["agent", "personalities"],
            &BTreeSet::new(),
            |_| false,
            || panic!()
        ));
    }
}
