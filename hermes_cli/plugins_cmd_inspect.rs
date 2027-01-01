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
    let desktop = super::desktop_plugin_halves::desktop_source(&local.files).is_some();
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
    if agent && yaml {
        let disclosure = super::plugin_capabilities::capability_disclosure(manifest);
        if disclosure["declared"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
        {
            result["capabilities"] = disclosure;
        }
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

/// A source is resolved from a single authenticated inventory. Browser parameters
/// never provide file names, manifest contents, verification flags or digests.
pub struct ReviewedSource<'a> {
    pub(crate) snapshot: &'a Value,
    pub(crate) name: &'a str,
    pub(crate) staged: &'a Value,
    pub(crate) files: BTreeSet<String>,
    pub(crate) catalog: bool,
    pub(crate) report: Value,
}
impl ReviewedSource<'_> {
    pub fn report(&self) -> &Value {
        &self.report
    }
}

pub(crate) fn text_param<'a>(v: &'a Value, k: &str) -> Result<&'a str, &'static str> {
    match &v[k] {
        Value::Null => Ok(""),
        Value::String(s) => Ok(s.trim()),
        _ => Err("invalid_params"),
    }
}

fn source_id(v: &Value) -> Result<String, &'static str> {
    let repo = v["repo"].as_str().ok_or("invalid_source")?;
    if repo.contains(['@', '#', '?']) || !(v["subdir"].is_null() || v["subdir"].is_string()) {
        return Err("invalid_source");
    }
    super::plugins_cmd_git::canonical_source(repo, v["subdir"].as_str())
}

pub fn review_source<'a>(
    snapshot: &'a Value,
    params: &Value,
    catalog: &[Value],
    removed: &[Value],
    platform: &str,
) -> Result<ReviewedSource<'a>, &'static str> {
    use super::{
        plugin_catalog::{match_removed, valid_name},
        plugins_cmd_git::normalize_exact_revision,
    };
    super::plugins_cmd_install::snapshot_generation(snapshot)?;
    let id = text_param(params, "identifier")?;
    let repo = text_param(params, "repo")?;
    let label = text_param(params, "catalog_name")?;
    let ident = if id.is_empty() { repo } else { id };
    let label = if label.is_empty() && valid_name(ident) {
        ident
    } else {
        label
    };
    let candidates = snapshot["staged"].as_object().ok_or("source_unavailable")?;
    let (name, staged, curated) = if !label.is_empty() {
        let pin = resolve_catalog_name(catalog, removed, label, platform)?;
        let (name, row) = candidates
            .get_key_value(label)
            .ok_or("source_unavailable")?;
        if source_id(&pin)? != source_id(row)?
            || row["class"] != "catalog"
            || row["catalog_pin"] != pin["sha"]
            || row["revision"] != pin["sha"]
        {
            return Err("source_moved");
        }
        (name, row, true)
    } else {
        if ident.is_empty() || (!repo.is_empty() && repo != ident) {
            return Err("invalid_source");
        }
        let (url, subdir) = ident
            .split_once('#')
            .map_or((ident, None), |(u, d)| (u, Some(d)));
        if url.contains(['@', '?']) {
            return Err("invalid_source");
        }
        let source = super::plugins_cmd_git::canonical_source(url, subdir)?;
        let mut found = candidates
            .iter()
            .filter(|(_, v)| source_id(v).as_ref() == Ok(&source));
        let (name, row) = found.next().ok_or("source_unavailable")?;
        if found.next().is_some() || row["class"] != "git" {
            return Err("ambiguous_source");
        }
        (name, row, false)
    };
    let repo = staged["repo"].as_str().ok_or("invalid_source")?;
    if !adopted(name)
        || match_removed(name, removed).is_some()
        || match_removed(repo, removed).is_some()
        || staged["local"] != true
        || staged["verified"] != true
        || staged["revoked"] != false
        || super::desktop_plugin_halves::digest(staged, "digest").is_none()
    {
        return Err("source_unavailable");
    }
    let revision = normalize_exact_revision(staged["revision"].as_str().unwrap_or(""))?;
    for key in ["ref", "inspected_sha"] {
        let requested = text_param(params, key)?;
        if !requested.is_empty() && normalize_exact_revision(requested)? != revision {
            return Err("source_moved");
        }
    }
    let files = staged["files"]
        .as_array()
        .ok_or("missing_inventory")?
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|p| {
                    !p.is_empty()
                        && !p.contains(['\\', ':'])
                        && !p.chars().any(char::is_control)
                        && p.split('/').all(|s| !matches!(s, "" | "." | ".."))
                })
                .map(String::from)
                .ok_or("invalid_inventory")
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    let local = LocalArtifacts {
        files,
        yaml_manifest: staged["manifest"].clone(),
        portable_manifest: staged["manifest"].clone(),
        locales_directory: staged["locales_directory"] == true,
        sha: revision,
    };
    let mut report = detect_components(&local, name);
    if report["agent"] != true && report["desktop"] != true {
        return Err("missing_components");
    }
    if report["agent"] == true
        && (report["agent_name"] != name.as_str() || staged["manifest"]["name"] != name.as_str())
    {
        return Err("manifest_mismatch");
    }
    report["sha"] = json!(local.sha);
    report["ok"] = json!(true);
    report["insecure"] = json!(false);
    report["warnings"] = json!([]);
    if report["desktop"] == true {
        let folder = desktop_folder_name(repo, staged["subdir"].as_str().unwrap_or_default());
        report["desktop_name"] = json!(super::desktop_plugin_install::checked_name(&folder)?);
    }
    Ok(ReviewedSource {
        snapshot,
        name,
        staged,
        files: local.files,
        catalog: curated,
        report,
    })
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
