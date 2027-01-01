//! Inspect a verified local artifact snapshot without importing code or cloning a repository.
use super::plugin_catalog::{adopted, exact_sha, strings};
use super::plugins_cmd_catalog::resolve_catalog_name;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Relative regular files only. The host excludes symlinks and reads manifests as data.
#[derive(Default)]
pub struct LocalArtifacts {
    pub files: BTreeSet<String>,
    pub yaml_manifest: Value,
    pub portable_manifest: Value,
    pub locales_directory: bool,
    pub sha: String,
}

fn manifest_name(data: &Value) -> Option<&str> {
    data["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn desktop_folder_name(repo: &str, subdir: &str) -> String {
    subdir
        .split(['/', '\\'])
        .rev()
        .find(|s| !matches!(*s, "" | "." | "desktop"))
        .unwrap_or_else(|| {
            repo.trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("")
                .trim_end_matches(".git")
        })
        .into()
}

pub fn detect_components(local: &LocalArtifacts, fallback: &str) -> Value {
    let has = |name: &str| local.files.contains(name);
    let yaml = has("plugin.yaml") || has("plugin.yml");
    let manifest = &local.yaml_manifest;
    let payload = has("__init__.py")
        || has("__init__.rs")
        || has("dashboard/manifest.json")
        || (local.locales_directory
            && (manifest["provides_locales"] == true
                || !strings(&manifest["provides_locales"]).is_empty()));
    let agent = (yaml && payload) || has("plugin.json");
    let desktop = has("plugin.js") || has("desktop/plugin.js");
    let name = agent.then(|| {
        yaml.then(|| manifest_name(manifest))
            .flatten()
            .or_else(|| {
                has("plugin.json")
                    .then(|| manifest_name(&local.portable_manifest))
                    .flatten()
            })
            .unwrap_or(fallback)
    });
    let mut result = json!({"agent":agent,"desktop":desktop,"agent_name":name});
    if agent && yaml && manifest.get("capabilities").is_some() {
        result["capabilities"] =
            json!({"declared":true,"requested":strings(&manifest["capabilities"])});
    }
    result
}

pub fn inspect_plugin_source(
    local: &LocalArtifacts,
    name: &str,
    catalog: &[Value],
    removed: &[Value],
    platform: &str,
) -> Result<Value, &'static str> {
    let entry = resolve_catalog_name(catalog, removed, name, platform)?;
    if !exact_sha(&local.sha) || entry["sha"] != local.sha.to_ascii_lowercase().as_str() {
        return Err("unverified artifact revision");
    }
    let mut result = detect_components(local, name);
    if result["agent"] != true && result["desktop"] != true {
        return Err("no plugin artifacts");
    }
    if result["agent"] == true
        && result["agent_name"]
            .as_str()
            .is_none_or(|id| id != name || !adopted(id))
    {
        return Err("manifest identity mismatch");
    }
    result["ok"] = json!(true);
    result["sha"] = entry["sha"].clone();
    result["warnings"] = json!([]);
    result["insecure"] = json!(false);
    result["desktop_name"] = if result["desktop"] == true {
        json!(desktop_folder_name(
            entry["repo"].as_str().unwrap_or(""),
            entry["subdir"].as_str().unwrap_or("")
        ))
    } else {
        Value::Null
    };
    Ok(result)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        name,
    }
}

pub const MANIFEST_MAX_BYTES: usize = 256 * 1024;
pub const RESULT_TTL_SECONDS: usize = 600;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        provides_locales,
    }
}

crate::native::inputs::required! {
    Disclosure {
        declared,
    }
    Found {
        agent,
        desktop,
    }
    Result {
        ok,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_alone_is_not_agent_code() {
        let mut local = LocalArtifacts::default();
        local.files.insert("plugin.yaml".into());
        local.files.insert("desktop/plugin.js".into());
        let result = detect_components(&local, "exa");
        assert_eq!(result["agent"], false);
        assert_eq!(result["desktop"], true);
        local.files.insert("__init__.rs".into());
        assert_eq!(detect_components(&local, "exa")["agent_name"], "exa");
    }

    #[test]
    fn folder_fallback() {
        assert_eq!(
            desktop_folder_name("https://github.com/org/repo.git", "desktop"),
            "repo"
        );
        assert_eq!(desktop_folder_name("", "tool/desktop"), "tool");
    }
}
