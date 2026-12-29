//! Provider declarations only. No credential lookup, plugin discovery or config load.
use super::config_defaults_env::{Entries, OptionalEnvVars};
use crate::providers::{ProviderProfile, Registry, ADOPTED_PROVIDERS};
use serde_json::json;
use std::collections::BTreeSet;

fn entries_for<'a>(
    profiles: impl IntoIterator<Item = &'a ProviderProfile>,
    skip: &BTreeSet<String>,
) -> Entries {
    let mut entries = Entries::new();
    for p in profiles {
        let row = p.as_mapping();
        if !ADOPTED_PROVIDERS.contains(&p.name()) || row["auth_type"] != "api_key" {
            continue;
        }
        let label = row["display_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(p.name());
        for name in p.strings("env_vars") {
            if name.is_empty()
                || name.starts_with("HERMES_")
                || skip.contains(name)
                || entries.contains_key(name)
            {
                continue;
            }
            let secret = !name.ends_with("_URL");
            let desc = if secret {
                "API key"
            } else {
                "base URL override"
            };
            let prompt = if secret {
                "API key"
            } else {
                "base URL (leave empty for default)"
            };
            entries.insert(
                name.into(),
                json!({
                    "description":format!("{label} {desc}"),
                    "prompt":format!("{label} {prompt}"),
                    "url":row["signup_url"].as_str().filter(|s| !s.is_empty()),
                    "password":secret,"category":"provider","advanced":true
                }),
            );
        }
    }
    entries
}

pub struct ProviderEnv<'a> {
    table: &'a OptionalEnvVars,
    names: BTreeSet<String>,
}

pub fn arm<'a>(
    table: &'a OptionalEnvVars,
    static_names: BTreeSet<String>,
    registry: &Registry,
) -> ProviderEnv<'a> {
    let catalog = entries_for(registry.bundled_profiles(), &static_names);
    let mut names = static_names;
    names.extend(catalog.keys().cloned());
    table.arm(move |_| Ok(catalog.clone()), None);
    ProviderEnv { table, names }
}

impl ProviderEnv<'_> {
    pub fn sync_registered_providers(&mut self, registry: &Registry) -> Result<(), String> {
        self.table.get("")?;
        let shared = registry.list_providers().into_iter().filter(|p| {
            !matches!(
                registry.provider_source(p.name()),
                None | Some("bundled" | "user")
            )
        });
        for (key, entry) in entries_for(shared, &self.names) {
            self.names.insert(key.clone());
            self.table.insert(key, entry);
        }
        Ok(())
    }

    pub fn core_declared_env_names(&self) -> Result<&BTreeSet<String>, String> {
        self.table.get("")?;
        Ok(&self.names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_provider_wins_and_static_entries_are_preserved() {
        let p = ProviderProfile::from_mapping(&json!({
            "name":"anthropic","env_vars":["A_KEY","A_URL","STATIC"]
        }))
        .unwrap();
        let q = ProviderProfile::from_mapping(&json!({
            "name":"custom","env_vars":["A_KEY"]
        }))
        .unwrap();
        let table = entries_for([&p, &q], &BTreeSet::from(["STATIC".into()]));
        assert_eq!(table.len(), 2);
        assert_eq!(table["A_KEY"]["description"], "anthropic API key");
        assert_eq!(table["A_URL"]["password"], false);
    }
}
