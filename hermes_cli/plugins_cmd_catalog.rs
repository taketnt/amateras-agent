//! Read-only catalog pin resolution and capability comparison.
use super::plugin_catalog::{
    adopted, entry_from_mapping, exact_sha, match_removed, normalize_repo, strings, valid_name,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn looks_like_catalog_name(s: &str) -> bool {
    valid_name(s)
}

pub fn normalized_platforms(platforms: &[String]) -> BTreeSet<String> {
    platforms
        .iter()
        .map(|s| match s.to_ascii_lowercase().as_str() {
            "windows" => "win32".to_owned(),
            "macos" => "darwin".to_owned(),
            other => other.to_owned(),
        })
        .collect()
}

pub fn resolve_catalog_name(
    entries: &[Value],
    removed: &[Value],
    name: &str,
    platform: &str,
) -> Result<Value, &'static str> {
    if !adopted(name) || match_removed(name, removed).is_some() {
        return Err("not admitted or withdrawn");
    }
    let mut found = entries.iter().filter(|e| e["name"] == name);
    let entry = found
        .next()
        .and_then(entry_from_mapping)
        .ok_or("catalog entry unavailable")?;
    if found.next().is_some()
        || match_removed(entry["repo"].as_str().unwrap_or(""), removed).is_some()
    {
        return Err("ambiguous or withdrawn source");
    }
    let supported = normalized_platforms(&strings(&entry["platforms"]));
    if !supported.is_empty() && supported.is_disjoint(&normalized_platforms(&[platform.into()])) {
        return Err("platform not supported");
    }
    Ok(entry)
}

pub fn at_catalog_pin(record: &Value, sha: &str) -> bool {
    exact_sha(sha)
        && ["sha", "pin"].iter().any(|&k| {
            record[k]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(sha))
        })
}

pub fn stale_catalog_pin(
    shipped_fallback: bool,
    installed_at: Option<u64>,
    tree_time: Option<u64>,
) -> bool {
    shipped_fallback && !matches!((installed_at, tree_time), (Some(i), Some(t)) if t > i)
}

pub fn same_source_catalog(entry: &Value, record: &Value) -> bool {
    let repository = |v: &Value| normalize_repo(v["repo"].as_str().unwrap_or_default());
    !repository(entry).is_empty()
        && repository(entry) == repository(record)
        && entry["subdir"].as_str().unwrap_or_default()
            == record["subdir"].as_str().unwrap_or_default()
}

pub fn catalog_annotation(record: &Value) -> Option<String> {
    let sha = record["sha"].as_str().filter(|s| exact_sha(s))?;
    let tier = record["tier"].as_str().unwrap_or("community");
    super::plugin_catalog::CATALOG_TIERS
        .contains(&tier)
        .then(|| format!("catalog:{tier}@{}", &sha[..8]))
}

pub fn plugin_surface(manifest: &Value) -> BTreeMap<String, BTreeSet<String>> {
    let mut surface = BTreeMap::new();
    for (key, src) in [
        ("capabilities", "capabilities"),
        ("tools", "provides_tools"),
        ("hooks", "provides_hooks"),
        ("middleware", "provides_middleware"),
        ("model_providers", "provides_model_providers"),
        ("python_dependencies", "python_dependencies"),
        ("requires_auth", "requires_auth"),
        ("requires_env", "requires_env"),
    ] {
        let items = if key == "hooks" && !manifest[src].is_array() {
            &manifest["hooks"]
        } else {
            &manifest[src]
        };
        let values = items
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().or_else(|| v["name"].as_str()))
            .map(str::to_owned)
            .collect();
        surface.insert(key.to_owned(), values);
    }
    surface
}

pub fn capability_changes(before: &Value, after: &Value) -> Value {
    let original = plugin_surface(before);
    let mut result = json!({});
    for (key, current) in plugin_surface(after) {
        let added: Vec<_> = current.difference(&original[&key]).collect();
        if !added.is_empty() {
            result[key.as_str()] = json!(added);
        }
    }
    result
}

crate::native::records::snapshot! {
    pub struct RepinResult {
        sha: String,
        changed: bool,
        installed_name: String,
        warnings: Vec<String>,
    }
}

pub fn lookup_surface_labels(key: &str) -> Option<&'static str> {
    match key {
        "capabilities" => Some("host capabilities"),
        "tools" => Some("tools"),
        "hooks" => Some("hooks"),
        "middleware" => Some("middleware"),
        "model_providers" => Some("model provider packages"),
        "python_dependencies" => Some("Python dependencies"),
        "desktop" => Some("Desktop UI half"),
        "requires_auth" => Some("your sign-in for"),
        "oauth" => Some("your OAuth sign-in for"),
        "requires_env" => Some("required environment variables"),
        "mcp_servers" => Some("MCP servers it starts or calls"),
        _ => None,
    }
}

pub fn matches_no_git_revision_extensions(value: &str) -> bool {
    matches!(value, ".mjs" | ".cjs" | ".jsx" | ".tsx")
}

pub fn matches_no_git_revision_files(value: &str) -> bool {
    matches!(
        value,
        "plugin.yaml"
            | "plugin.yml"
            | "plugin.json"
            | "mcp.json"
            | "pyproject.toml"
            | "package.json"
            | "package-lock.json"
            | "uv.lock"
    )
}

pub fn matches_presence_surfaces(value: &str) -> bool {
    matches!(value, "desktop")
}

pub fn matches_no_git_revision_dirs(value: &str) -> bool {
    matches!(
        value,
        "dashboard" | "desktop" | "skills" | "sidecar" | "node_modules"
    )
}

pub fn matches_login_backend_tiers(value: &str) -> bool {
    matches!(value, "official" | "verified")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        name,
        sha => "",
        tier || "community",
    }
    Data {
        catalog_name,
        sha || "",
        tier,
    }
    Record {
        allow_removed,
        catalog,
        catalog_name,
        catalog_tier || "community",
        pinned,
        source || "",
    }
    Row {
        catalog,
        catalog_name,
        pinned,
        reviewed_pin || "",
        revision || "",
        source || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        name,
        requires_env,
    }
    Scope {
        entries,
    }
}

crate::native::inputs::required! {
    Block {
        name,
    }
    Data {
        catalog_name,
    }
    Local {
        dir,
    }
    Same {
        name,
        pin,
        tier,
    }
    Scope {
        index_field ["index"],
    }
    Sidecar {
        catalog_name,
        sha,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Scope {
        index_field ["index"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Block {
        pin,
    }
    Local {
        sidecar,
    }
    Sidecar {
        catalog_name,
        pin || "",
        repo,
        tier || "community",
    }
}

crate::native::inputs::edits! {
    Migrated {
        pop_catalog_name remove ["catalog_name"] => null,
        pop_catalog_tier remove ["catalog_tier"] => null,
    }
}

crate::native::inputs::assign! {
    Migrated {
        set_catalog ["catalog"],
    }
    Row {
        set_catalog_sha ["catalog_sha"],
        set_catalog_version ["catalog_version"],
        set_update_available ["update_available"],
    }
    Scope {
        set_index ["index"],
    }
}

crate::native::inputs::checks! {
    Block {
        has_pin ["pin"] truthy,
    }
    Record {
        allow_removed_is_true ["allow_removed"] eq => true,
        has_allow_removed ["allow_removed"] truthy,
        pinned_is_not_true ["pinned"] ne => true,
    }
    Row {
        pinned_is_true ["pinned"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Data {
        sha_lower ["sha"] lower true true => "",
    }
    Record {
        revision_lower ["revision"] lower true true => "",
    }
    Row {
        revision_lower ["revision"] lower true true => "",
    }
    Sidecar {
        pin_lower ["pin"] lower true true => "",
        sha_lower ["sha"] lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_and_platform() {
        assert!(!at_catalog_pin(&json!({"pin":"tag"}), "tag"));
        assert!(at_catalog_pin(
            &json!({"pin":"F".repeat(40)}),
            &"f".repeat(40)
        ));
        assert!(normalized_platforms(&["MacOS".into()]).contains("darwin"));
        assert!(stale_catalog_pin(true, Some(2), Some(2)));
    }

    #[test]
    fn detects_added_environment_names_only() {
        let diff = capability_changes(
            &json!({}),
            &json!({"requires_env":[{"name":"EXA_API_KEY","default":"private"}]}),
        );
        assert_eq!(diff, json!({"requires_env":["EXA_API_KEY"]}));
    }
}
