//! Parse local manifest data without importing plugin code.
use super::plugin_identity::tree_key;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

pub const SUPPORTED_MANIFEST_VERSION: u64 = 2;
pub const MANIFEST_FILES: [&str; 3] = ["plugin.yaml", "plugin.yml", "plugin.json"];

fn slug(key: &str) -> String {
    let raw: String = key
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = raw.trim_matches(['-', '_']);
    if name.is_empty() {
        "plugin".into()
    } else {
        name.into()
    }
}

pub fn portable_data_namespace(key: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
    format!("agent-plugin-{}-{}", slug(key), &digest[..8])
}

pub fn portable_mcp_server_name(_key: &str, server: &str) -> String {
    slug(server)
}

#[derive(Clone)]
pub struct PluginManifest {
    pub name: String,
    pub key: String,
    pub kind: String,
    pub version: String,
    pub requires_plugins: Vec<String>,
    pub data: Value,
}

fn version_tuple(version: &str) -> Option<[u64; 3]> {
    let head = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut tuple = [0; 3];
    for (n, part) in head.split('.').take(3).enumerate() {
        let digits: String = part
            .trim()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        tuple[n] = digits.parse().ok()?;
    }
    Some(tuple)
}

pub fn version_satisfies(spec: &str, current: &str) -> bool {
    let Some(cur) = version_tuple(current) else {
        return true;
    };
    spec.split(',').map(str::trim).all(|clause| {
        let op = [">=", "<=", "==", "!=", ">", "<"]
            .into_iter()
            .find(|op| clause.starts_with(*op))
            .unwrap_or("");
        let Some(target) = version_tuple(&clause[op.len()..]) else {
            return true;
        };
        match op {
            "<=" => cur <= target,
            "==" => cur == target,
            "!=" => cur != target,
            ">" => cur > target,
            "<" => cur < target,
            _ => cur >= target,
        }
    })
}

pub fn parse_manifest(data: Value, dir: &str, prefix: &str) -> io::Result<PluginManifest> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid plugin manifest");
    if !data.is_object() {
        return Err(invalid());
    }
    let name = data["name"].as_str().unwrap_or(dir);
    if name.trim().is_empty() || name.contains(['/', '\\']) || matches!(name, "." | "..") {
        return Err(invalid());
    }
    let key = tree_key(prefix, dir, name);
    let kind = match data["kind"].as_str() {
        Some(s @ ("backend" | "exclusive" | "platform" | "model-provider")) => s,
        _ => "standalone",
    };
    let version = match &data["version"] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let requires_plugins = data["requires_plugins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().or_else(|| v["id"].as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(PluginManifest {
        name: name.into(),
        key,
        kind: kind.into(),
        version,
        requires_plugins,
        data,
    })
}

pub fn parse_manifest_file(
    dir: &Path,
    prefix: &str,
    parse_yaml: impl Fn(&str) -> io::Result<Value>,
) -> io::Result<Option<PluginManifest>> {
    if dir.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let leaf = dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(io::ErrorKind::InvalidInput)?;
    for file in MANIFEST_FILES {
        let path = dir.join(file);
        if path.is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if !path.try_exists()? {
            continue;
        }
        if !path.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let bytes = fs::read_to_string(path)?;
        let text = bytes.trim_start_matches('\u{feff}');
        let data = if file == "plugin.json" {
            serde_json::from_str(text)?
        } else {
            parse_yaml(text)?
        };
        return parse_manifest(data, leaf, prefix).map(Some);
    }
    Ok(None)
}

pub fn require_declared_env(manifest: &PluginManifest, name: &str) -> Result<(), &'static str> {
    if super::config::platform_manifest_env_entries(&manifest.data, true)
        .iter()
        .any(|e| e.name == name)
    {
        Ok(())
    } else {
        Err("undeclared plugin environment variable")
    }
}

pub fn validate_config_schema(plugin: &str, schema: &Value, settings: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if !settings.is_object() {
        return out;
    }
    for (key, spec) in schema.as_object().into_iter().flatten() {
        let path = format!("plugins.entries.{plugin}.settings.{key}");
        let Some(v) = settings.get(key) else {
            if runtime_inputs::Spec(spec).required() == true && spec.get("default").is_none() {
                out.push(format!(
                    "{path} is required by the plugin's config_schema but is not set"
                ));
            }
            continue;
        };
        let ty = runtime_inputs::Spec(spec)
            .type_field()
            .as_str()
            .unwrap_or_default();
        let ok = match ty.to_ascii_lowercase().as_str() {
            "str" | "string" | "secret" => v.is_string(),
            "int" | "integer" => v.is_i64() || v.is_u64(),
            "float" | "number" => v.is_number(),
            "bool" | "boolean" => v.is_boolean(),
            "list" | "array" => v.is_array(),
            "dict" | "object" => v.is_object(),
            _ => true,
        };
        if !ok {
            out.push(format!("{path} should be {ty}"));
        }
    }
    out
}

pub fn resolve_plugin_load_order(all: &BTreeMap<String, PluginManifest>) -> Vec<String> {
    let mut edges = BTreeMap::new();
    for (k, m) in all {
        let mut deps = BTreeSet::new();
        for id in &m.requires_plugins {
            let key = all
                .get_key_value(id)
                .map(|(key, _)| key)
                .or_else(|| all.iter().find(|(_, v)| &v.name == id).map(|(key, _)| key));
            if let Some(dep) = key.filter(|d| *d != k) {
                deps.insert(dep.clone());
            }
        }
        edges.insert(k.clone(), deps);
    }
    let mut order = Vec::new();
    while !edges.is_empty() {
        let ready: Vec<_> = edges
            .iter()
            .filter(|(_, d)| d.is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        if ready.is_empty() {
            return all.keys().cloned().collect();
        }
        for k in ready {
            edges.remove(&k);
            for d in edges.values_mut() {
                d.remove(&k);
            }
            order.push(k);
        }
    }
    order
}

crate::native::patterns::compiled!(
    VERSION_COMPARATOR_PATTERN,
    r#"\A(?:^\s*(>=|<=|==|!=|>|<)\s*(.+?)\s*$)"#
);

crate::native::patterns::compiled!(VERSION_SEGMENT_PATTERN, r#"^\d+"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        api_version,
        capabilities,
        description => "",
        emits || [],
        homepage || "",
        hooks => [],
        kind => "standalone",
        listens || [],
        manifest_version => 1,
        optional_env,
        provides_locales,
        provides_middleware => [],
        provides_model_providers,
        provides_tools => [],
        requires_env,
    }
    Item {
        endonym,
        version_range,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Spec {
        required,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Data {
        name,
    }
    Item {
        endonym,
        id,
        rtl,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        kind ["kind"],
    }
    Item {
        rtl ["rtl"],
    }
    SourceText {
        provider_profile ["ProviderProfile"],
        register_provider ["register_provider"],
    }
    Spec {
        default_field ["default"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        legacy_config_key,
    }
    Dep {
        id,
    }
}

crate::native::inputs::assign! {
    EntryMeta {
        set_endonym ["endonym"],
        set_rtl ["rtl"],
    }
}

crate::native::inputs::checks! {
    Spec {
        has_required ["required"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dependencies_and_cycle_fallback() {
        let a = parse_manifest(json!({"requires_plugins":["b"]}), "a", "").unwrap();
        let b = parse_manifest(json!({"requires_env":[{"name":"A"}]}), "b", "").unwrap();
        assert!(require_declared_env(&b, "A").is_ok());
        assert!(require_declared_env(&b, "B").is_err());
        let mut map = BTreeMap::from([("a".into(), a), ("b".into(), b)]);
        assert_eq!(resolve_plugin_load_order(&map), ["b", "a"]);
        map.get_mut("b").unwrap().requires_plugins.push("a".into());
        assert_eq!(resolve_plugin_load_order(&map), ["a", "b"]);
    }

    #[test]
    fn semantic_checks() {
        assert!(version_satisfies(">=1.1,<2", "v1.3-rc"));
        assert!(!version_satisfies("!=1.2", "1.2.0"));
        assert_eq!(
            validate_config_schema("p", &json!({"a":{"type":"int"}}), &json!({"a":true})).len(),
            1
        );
    }
}
