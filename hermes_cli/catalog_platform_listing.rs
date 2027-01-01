//! Local platform catalog views. Only verified metadata may reach an installer.
use super::{
    platforms::{adopted, PLATFORMS},
    plugin_catalog_presence::{disclosure, first_sentence},
};
use crate::gateway::platform_registry::PlatformRegistry;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path, time::UNIX_EPOCH};

pub const LAZY_OFF: &str = "lazy_installs_off";
pub const BLOCKED_REASON: &str =
    "security.allow_lazy_installs is off. Setup cannot install plugins.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogPlatform {
    pub name: String,
    pub title: String,
    pub badge: &'static str,
    pub summary: String,
    pub disclosure: String,
    pub blocked: &'static str,
    pub install_command: String,
}

impl CatalogPlatform {
    pub fn to_dict(&self) -> Value {
        json!({"name":self.name,"title":self.title,"badge":self.badge,"summary":self.summary,
            "disclosure":self.disclosure,"blocked":self.blocked,"install_command":self.install_command,
            "blocked_reason":if self.blocked == LAZY_OFF { BLOCKED_REASON } else { "" }})
    }
}

pub(super) fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default().trim()
}

pub fn badge_for(entry: &Value) -> Option<&'static str> {
    match field(entry, "tier") {
        "official" => Some("official"),
        "verified" => Some("verified"),
        _ => None,
    }
}

pub fn platform_list_signature(home: &Path, manifest_stamp: &str) -> String {
    let modified = |name: &str| {
        home.join(name)
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos().to_string())
            .unwrap_or_else(|| "None".to_owned())
    };
    let input = format!(
        "({}, {}, {manifest_stamp})",
        modified("gateway_state.json"),
        modified("config.yaml")
    );
    format!("{:x}", Sha256::digest(input.as_bytes()))[..16].to_owned()
}

pub fn installed_catalog_names(records: &[Value], enabled: &BTreeSet<String>) -> BTreeSet<String> {
    records
        .iter()
        .filter_map(|r| {
            let name = field(r, "catalog_name");
            (adopted(name)
                && r["directory_present"] == true
                && [
                    field(r, "key"),
                    field(r, "directory_name"),
                    field(&r["manifest"], "name"),
                ]
                .iter()
                .any(|v| !v.is_empty() && enabled.contains(*v)))
            .then(|| name.to_owned())
        })
        .collect()
}

pub fn provided_platforms(registry: &PlatformRegistry, scope: Option<&str>) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    for name in PLATFORMS {
        if let Some(entry) = registry.get(scope, name) {
            result.insert(name.into());
            let plugin = field(&entry.metadata, "plugin_name");
            if !plugin.is_empty() {
                result.insert(plugin.into());
            }
        }
    }
    result
}

pub fn platforms_of(registry: &PlatformRegistry, scope: Option<&str>, plugin: &str) -> Vec<String> {
    PLATFORMS
        .into_iter()
        .filter(|name| {
            registry.get(scope, name).is_some_and(|entry| {
                let owner = field(&entry.metadata, "plugin_name");
                if owner.is_empty() {
                    *name == plugin
                } else {
                    owner == plugin
                }
            })
        })
        .map(str::to_owned)
        .collect()
}

#[derive(Default)]
pub struct Availability {
    pub installed: BTreeSet<String>,
    pub provided: BTreeSet<String>,
    pub removed: BTreeSet<String>,
    /// Names approved for the local OS, application version and pinned license.
    pub compatible: BTreeSet<String>,
    pub allow_lazy_installs: bool,
}

impl Availability {
    pub(super) fn eligible(&self, entry: &Value) -> bool {
        let name = field(entry, "name");
        adopted(name)
            && entry["category"] == "platform"
            && self.compatible.contains(name)
            && !self.installed.contains(name)
            && !self.provided.contains(name)
            && !self.removed.contains(name)
            && !self.removed.contains(field(entry, "repo"))
            && badge_for(entry).is_some()
    }
}

pub fn available_catalog_platforms(
    entries: &[Value],
    state: &Availability,
) -> Vec<CatalogPlatform> {
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    for entry in entries.iter().filter(|item| state.eligible(item)) {
        let name = field(entry, "name");
        if !seen.insert(name) {
            continue;
        }
        let description = field(entry, "description");
        let title = field(entry, "title");
        rows.push(CatalogPlatform {
            name: name.into(),
            title: if title.is_empty() { name } else { title }.into(),
            badge: badge_for(entry).expect("checked tier"),
            summary: first_sentence(description),
            disclosure: disclosure(description),
            blocked: if state.allow_lazy_installs {
                ""
            } else {
                LAZY_OFF
            },
            install_command: format!("amateras plugins install {name}"),
        });
    }
    rows.sort_by_key(|row| row.title.to_lowercase());
    rows
}

/// The host verifies consent, package digest, license and profile before
/// applying a local package. The catalog reader cannot fetch or execute code.
pub trait LocalInstaller {
    fn installed(&self, name: &str) -> bool;
    fn authorize(&self, name: &str) -> bool;
    fn install_verified_local(&mut self, name: &str) -> bool;
    fn refresh_registry(&mut self) -> &PlatformRegistry;
}

pub fn install_catalog_platform(
    host: &mut impl LocalInstaller,
    scope: Option<&str>,
    name: &str,
    entries: &[Value],
    state: &Availability,
) -> Value {
    if !adopted(name) {
        return json!({"ok":false,"error":"unsupported_platform"});
    }
    let mut already = host.installed(name);
    if !already {
        let Some(row) = available_catalog_platforms(entries, state)
            .into_iter()
            .find(|p| p.name == name)
        else {
            return json!({"ok":false,"error":"unavailable"});
        };
        if !row.blocked.is_empty() {
            return json!({"ok":false,"error":BLOCKED_REASON,"install_command":row.install_command});
        }
        if !host.authorize(name) {
            return json!({"ok":false,"error":"approval_required"});
        }
        let success = host.install_verified_local(name);
        if !host.installed(name) {
            return json!({"ok":false,"error":"install_failed","install_command":row.install_command});
        }
        already = !success;
    }
    let platforms = platforms_of(host.refresh_registry(), scope, name);
    let warnings = if platforms.is_empty() {
        vec![format!("Restart Amateras to load {name}.")]
    } else {
        Vec::new()
    };
    json!({"ok":true,"plugin_name":name,"platforms":platforms,"warnings":warnings,"already_installed":already})
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        activation || {},
        error || "",
        ok,
        plugin_name,
        warnings || [],
    }
}

crate::native::inputs::required! {
    Record {
        catalog_name,
    }
}

crate::native::inputs::checks! {
    Result {
        has_ok ["ok"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_ineligible_platforms_and_explains_block() {
        let entries = ["teams","slack","api_server"].map(|name|
            json!({"name":name,"tier":"verified","category":"platform","description":"Chat. Disclosure: local"}));
        let state = Availability {
            compatible: ["teams", "slack", "api_server"].map(str::to_owned).into(),
            removed: ["teams".to_owned()].into(),
            ..Default::default()
        };
        let rows = available_catalog_platforms(&entries, &state);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "slack");
        assert_eq!(rows[0].to_dict()["blocked_reason"], BLOCKED_REASON);
    }
}
