//! Local process and plugin catalog invalidation. Settings and command data
//! never leave the host as plaintext in fingerprint parts or diagnostics.
use super::plugin_sdk::model_host::ModelManifest;
use crate::providers::{ProviderProfile, Registry};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

// JSON strings in the upstream catalog key use ASCII escapes, including
// surrogate pairs for code points outside the BMP. Escape before sorting.
fn ascii_string(text: &str) -> String {
    use std::fmt::Write;
    let quoted = Value::String(text.to_owned()).to_string();
    let mut out = String::with_capacity(quoted.len());
    for unit in quoted.encode_utf16() {
        if unit < 127 {
            out.push(unit as u8 as char);
        } else {
            write!(out, "\\u{unit:04x}").expect("writing to a string");
        }
    }
    out
}

fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut fields: Vec<_> = map
                .iter()
                .map(|(key, v)| format!("{}:{}", ascii_string(key), canonical(v)))
                .collect();
            fields.sort();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(a) => {
            let children: Vec<_> = a.iter().map(canonical).collect();
            format!("[{}]", children.join(","))
        }
        Value::String(s) => ascii_string(s),
        other => other.to_string(),
    }
}

fn digest(data: &str) -> String {
    format!("{:x}", Sha256::digest(data.as_bytes()))
}

/// The caller supplies the provider's resolved local binary and declared
/// overrides. No process is launched and no login environment is inherited.
pub fn process_catalog_identity<'a>(
    registry: &'a Registry,
    provider: &str,
    env: &BTreeMap<String, String>,
    binary: Option<&Path>,
) -> (Option<&'a ProviderProfile>, Vec<String>) {
    let Some(profile) = registry
        .get_provider_profile(provider)
        .filter(|p| p.as_mapping()["auth_type"] == "external_process")
    else {
        return (None, Vec::new());
    };
    let arg = profile.as_mapping()["process_args_env_var"].as_str();
    let mut parts = Vec::new();
    for key in profile.strings("process_command_env_vars").chain(arg) {
        if !key.is_empty() {
            let raw = env.get(key).map(String::as_str).unwrap_or_default();
            parts.push(format!("process_env={}", digest(&format!("{key}={raw}"))));
        }
    }
    let real = binary
        .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_owned()))
        .unwrap_or_default();
    parts.push(format!("binary={}", digest(&real.to_string_lossy())));
    (Some(profile), parts)
}

pub fn settings_keys(
    package: &Path,
    manifest: &ModelManifest,
    parent_manifest_name: Option<&str>,
) -> Vec<String> {
    let Some(parent) = package
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
    else {
        return Vec::new();
    };
    let Some(leaf) = package.file_name().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let scoped = format!("{parent}/{leaf}");
    if manifest.key.contains('/') {
        let owner = parent_manifest_name
            .filter(|name| !name.is_empty())
            .unwrap_or(parent);
        vec![scoped, owner.to_owned()]
    } else if parent == "model-providers" {
        vec![manifest.key.clone(), scoped]
    } else {
        vec![manifest.key.clone()]
    }
}

fn saved_settings(config: &Value, key: &str, defaults: &BTreeSet<String>) -> Option<Value> {
    let plugins = &config["plugins"];
    let entry = &plugins["entries"][key];
    let mut found = serde_json::Map::new();
    for (place, value) in [
        ("settings", &entry["settings"]),
        ("config", &entry["config"]),
        ("legacy", &plugins[key]),
    ] {
        if place == "legacy"
            && (defaults.contains(key) || matches!(key, "entries" | "enabled" | "disabled"))
        {
            continue;
        }
        if value.as_object().is_some_and(|m| !m.is_empty()) {
            found.insert(format!("{key}:{place}"), value.clone());
        }
    }
    (!found.is_empty()).then_some(Value::Object(found))
}

/// Use the pinned catalog format for settings from the active home layer.
pub fn plugin_settings_identity(
    keys: &[String],
    default_plugin_keys: &BTreeSet<String>,
    read_config: impl FnOnce() -> Option<Value>,
) -> Vec<String> {
    if keys.is_empty() {
        return Vec::new();
    }
    let Some(config) = read_config().filter(Value::is_object) else {
        return vec!["plugin_settings=unreadable".into()];
    };
    let settings: Vec<_> = keys
        .iter()
        .filter_map(|key| saved_settings(&config, key, default_plugin_keys))
        .collect();
    if settings.is_empty() {
        return Vec::new();
    }
    let encoded = canonical(&Value::Array(settings));
    let hash = crate::utils::files::content_digest(encoded.as_bytes());
    vec![format!("plugin_settings={hash}")]
}

pub fn drop_outdated_catalog_memo<E>(
    provider: &str,
    entry: &Value,
    fingerprint: &str,
    invalidate: impl FnOnce(&str) -> Result<(), E>,
) -> bool {
    entry.is_object() && entry["fp"] != fingerprint && invalidate(provider).is_ok()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        config,
        fp,
        settings,
    }
}

crate::native::inputs::assign! {
    Found {
        set_legacy ["legacy"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_settings_change_the_memo() {
        let keys = ["example".to_owned()];
        let identity = |settings: Value| {
            plugin_settings_identity(&keys, &BTreeSet::new(), || {
                Some(json!({"plugins":{"entries":{"example":{"settings":settings}}}}))
            })
        };
        let a = identity(json!({"a":1,"b":"private value"}));
        let b = identity(json!({"b":"private value","a":1}));
        assert_eq!(a, b);
        assert_eq!(a[0], "plugin_settings=f7149262a01b9b8127ac2c96dff6ae7c");
        let unicode = identity(json!({"日本語":"☀😀\u{7f}"}));
        assert_eq!(
            unicode[0],
            "plugin_settings=7c80830eb19ea8e4b31247a65e6d804a"
        );
        assert_ne!(a, identity(json!({"a":2})));
        assert!(!a[0].contains("private value"));
        let row = json!({"fp":a[0]});
        assert!(!drop_outdated_catalog_memo::<()>(
            "custom",
            &row,
            &a[0],
            |_| panic!()
        ));
        assert!(drop_outdated_catalog_memo(
            "custom",
            &row,
            "changed",
            |_| Ok::<_, ()>(())
        ));
    }

    #[test]
    fn nested_and_provider_keys() {
        let manifest = ModelManifest {
            key: "owner/provider".into(),
            declared_env: BTreeSet::new(),
        };
        assert_eq!(
            settings_keys(Path::new("owner/provider"), &manifest, Some("package")),
            ["owner/provider", "package"]
        );
        assert!(plugin_settings_identity(&[], &BTreeSet::new(), || panic!()).is_empty());
    }
}
