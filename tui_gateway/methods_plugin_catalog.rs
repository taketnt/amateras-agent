//! Profile-local catalog resolution. Only the host supplies catalog and removal snapshots.
use crate::hermes_cli::{
    plugin_catalog::{entry_from_mapping, match_removed},
    plugin_catalog_presence::Catalog,
    plugins_cmd_catalog::looks_like_catalog_name,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub struct PublishedCatalog {
    available: bool,
    entries: Vec<Value>,
}

impl PublishedCatalog {
    /// Keep ambiguous pins out of all three views, even if only one passes validation.
    pub fn new(entries: &[Value], removed: &[Value]) -> Self {
        let mut seen = BTreeSet::new();
        let duplicates: BTreeSet<_> = entries
            .iter()
            .filter_map(|v| v["name"].as_str())
            .filter(|&name| !seen.insert(name))
            .collect();
        let entries_allowed = entries
            .iter()
            .filter_map(entry_from_mapping)
            .filter(|entry| {
                let name = entry["name"].as_str().unwrap_or_default();
                let repo = entry["repo"].as_str().unwrap_or_default();
                !duplicates.contains(name)
                    && match_removed(name, removed).is_none()
                    && match_removed(repo, removed).is_none()
            })
            .collect();
        Self {
            available: !entries.is_empty(),
            entries: entries_allowed,
        }
    }
    pub fn lookup(&self, name: &str) -> Value {
        let name = name.trim();
        if !looks_like_catalog_name(name) {
            return json!({"status":"invalid_name"});
        }
        if !self.available {
            return json!({"status":"unavailable"});
        }
        let Some(entry) = self.entries.iter().find(|e| e["name"] == name) else {
            return json!({"status":"unknown"});
        };
        json!({"status":"found","entry":{"name":name,"repo":entry["repo"],"sha":entry["sha"],
            "subdir":entry["subdir"],"tier":entry["tier"]}})
    }
    pub(super) fn entries(&self) -> &[Value] {
        &self.entries
    }
    pub(super) fn presence<'a>(&'a self, source: &'a Catalog<'_>) -> Catalog<'a> {
        Catalog {
            entries: &self.entries,
            manifests: source.manifests,
            facts: source.facts,
            context: source.context,
            host: source.host,
            interactive: source.interactive,
            allow_probe: source.allow_probe,
        }
    }
}
