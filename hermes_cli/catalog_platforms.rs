//! Recover missing platform registrations using reviewed local metadata only.
use super::{
    catalog_platform_listing::{field, install_catalog_platform, Availability, LocalInstaller},
    platforms::adopted,
};
use crate::gateway::run_catalog_recovery::{CatalogStart, RecoveryAction};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

fn env_names(rows: &Value) -> BTreeSet<String> {
    rows.as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let name = v.as_str().unwrap_or_else(|| field(v, "name")).trim();
            (!name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
            .then(|| name.to_owned())
        })
        .collect()
}

pub fn served_env(manifests: &[Value], disabled: &BTreeSet<String>) -> BTreeSet<String> {
    manifests
        .iter()
        .filter(|item| {
            let name = field(item, "name");
            adopted(name) && item["kind"] == "platform" && !disabled.contains(name)
        })
        .flat_map(|item| env_names(&item["requires_env"]))
        .collect()
}

#[derive(Default)]
pub struct Settings {
    pub availability: Availability,
    pub entries: Vec<Value>,
    pub recorded: BTreeSet<String>,
    pub disabled: BTreeSet<String>,
    pub owned: BTreeSet<String>,
    pub defaults: BTreeSet<String>,
    /// Presence only. Never supply environment values.
    pub present_env: BTreeSet<String>,
    pub served_env: BTreeSet<String>,
}

pub fn pending_entries(settings: &Settings) -> Vec<&Value> {
    let mut seen = BTreeSet::new();
    settings
        .entries
        .iter()
        .filter(|entry| {
            let name = field(entry, "name");
            if !settings.availability.eligible(entry)
                || settings.owned.contains(name)
                || settings.disabled.contains(name)
                || settings.recorded.contains(name)
            {
                return false;
            }
            let raw = &entry["capabilities"]["requires_env"];
            let names = env_names(raw);
            !names.is_empty()
                && raw.as_array().is_some_and(|list| list.len() == names.len())
                && names.is_subset(&settings.present_env)
                && !names.is_subset(&settings.served_env)
                && seen.insert(name.to_owned())
        })
        .collect()
}

pub fn install_due_on_disk(settings: &Settings) -> bool {
    settings.availability.allow_lazy_installs
        && pending_entries(settings)
            .iter()
            .any(|entry| settings.defaults.contains(field(entry, "name")))
}

pub fn startup_action(
    start: &CatalogStart,
    home: &Path,
    recall_required: bool,
    settings: &Settings,
) -> RecoveryAction {
    start.recover_in(home, recall_required, install_due_on_disk(settings))
}

pub trait RecoveryHost: LocalInstaller {
    /// Bound to one authorized profile. Include changes to authorization in the fingerprint.
    fn fingerprint(&self) -> String;
    fn local_snapshot(&self) -> Result<Settings, String>;
    fn report(&mut self, name: &str, status: &str);
}

#[derive(Default)]
pub struct Recovery {
    attempted: BTreeMap<PathBuf, String>,
}

impl Recovery {
    pub fn retire(&mut self, home: &Path) {
        self.attempted.remove(home);
    }

    pub fn recover_in(
        &mut self,
        home: &Path,
        scope: Option<&str>,
        host: &mut impl RecoveryHost,
    ) -> Vec<String> {
        let mut installed = Vec::new();
        let mut seen = BTreeSet::new();
        if self.attempted.get(home) == Some(&host.fingerprint()) {
            return installed;
        }
        for _ in 0..3 {
            let before = host.fingerprint();
            let Ok(settings) = host.local_snapshot() else {
                host.report("", "catalog_unavailable");
                break;
            };
            for entry in pending_entries(&settings) {
                let name = field(entry, "name");
                if !seen.insert(name.to_owned()) {
                    continue;
                }
                if !settings.defaults.contains(name) {
                    host.report(name, "manual_install_required");
                    continue;
                }
                if !settings.availability.allow_lazy_installs {
                    host.report(name, "lazy_installs_off");
                    continue;
                }
                if host.fingerprint() != before {
                    seen.remove(name);
                    break;
                }
                let result = install_catalog_platform(
                    host,
                    scope,
                    name,
                    &settings.entries,
                    &settings.availability,
                );
                if result["ok"] == true {
                    if result["already_installed"] != true {
                        installed.push(name.to_owned());
                    }
                } else {
                    host.report(name, field(&result, "error"));
                }
            }
            let after = host.fingerprint();
            let stable = before == after;
            self.attempted.insert(home.to_owned(), after);
            if stable {
                break;
            }
        }
        installed
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        name,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        category,
    }
}

crate::native::inputs::required! {
    Outcome {
        installed,
    }
}

crate::native::inputs::checks! {
    Raw {
        category_is_platform ["category"] eq => "platform",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recovery_excludes_disabled_and_already_served_environment() {
        let mut settings = Settings::default();
        settings.entries.push(
            json!({"name":"slack","category":"platform","tier":"official",
            "capabilities":{"requires_env":["SLACK_BOT_TOKEN","SLACK_APP_TOKEN"]}}),
        );
        settings.availability.compatible.insert("slack".into());
        settings.defaults.insert("slack".into());
        settings.availability.allow_lazy_installs = true;
        settings.present_env.insert("SLACK_APP_TOKEN".into());
        assert!(!install_due_on_disk(&settings));
        settings.present_env.insert("SLACK_BOT_TOKEN".into());
        assert!(install_due_on_disk(&settings));
        settings.served_env = settings.present_env.clone();
        assert!(!install_due_on_disk(&settings));
        settings.served_env.clear();
        settings.disabled.insert("slack".into());
        assert!(!install_due_on_disk(&settings));
    }
}
