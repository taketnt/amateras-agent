//! Diagnostics for user and project copies that shadow bundled plugins.
//! The discovery host supplies accepted manifests in discovery order.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

pub fn message(name: &str, path: &Path, error: &str) -> String {
    format!(
        "Your copy of '{name}' at {} failed to load ({error}), so it is off. \
         Delete or rename that folder to use the built-in copy.",
        path.display()
    )
}

pub fn remedy(name: &str, path: &Path) -> String {
    format!(
        "Your copy of '{name}' at {} is off. Delete or rename that folder to use the built-in copy.",
        path.display()
    )
}

fn key(manifest: &Value) -> Option<&str> {
    manifest["key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| manifest["name"].as_str().filter(|s| !s.is_empty()))
}

fn path(manifest: &Value) -> Option<&Path> {
    manifest["path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(Path::new)
}

fn custom(manifest: &Value) -> bool {
    matches!(manifest["source"].as_str(), Some("user" | "project"))
}

pub fn has_bundled_twin(name: &str, accepted: &[Value]) -> bool {
    accepted
        .iter()
        .any(|item| item["source"] == "bundled" && key(item) == Some(name))
}

pub fn warn_if_override(manifest: &Value, accepted: &[Value]) -> Option<String> {
    let name = key(manifest)?;
    if custom(manifest) && has_bundled_twin(name, accepted) {
        Some(remedy(name, path(manifest)?))
    } else {
        None
    }
}

pub fn warn_if_dashboard_override(plugin: &Value, bundled: &BTreeSet<String>) -> Option<String> {
    let name = plugin["name"].as_str()?;
    if plugin["source"] == "bundled" || !bundled.contains(name) {
        return None;
    }
    Some(remedy(name, Path::new(plugin["_dir"].as_str()?).parent()?))
}

// Compare discovery paths lexically. Following a symlink would change ownership.
fn absolute(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in std::path::absolute(path).ok()?.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    #[cfg(windows)]
    let out = PathBuf::from(out.to_string_lossy().to_lowercase());
    Some(out)
}

fn under(path: &Path, root: &Path) -> bool {
    match (absolute(path), absolute(root)) {
        (Some(p), Some(base)) => p.starts_with(base),
        _ => false,
    }
}

fn dashboard_name(dir: &Path) -> Option<String> {
    let file = dir.join("dashboard/manifest.json");
    if !file.is_file() {
        return None;
    }
    let text = fs::read_to_string(file).ok()?;
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let fields = value.as_object()?;
    let name = match fields.get("name") {
        None => dir.file_name()?.to_str()?,
        Some(v) => v.as_str()?,
    };
    (!name.is_empty()).then(|| name.to_owned())
}

pub fn bundled_dashboard_names(root: &Path) -> BTreeSet<String> {
    let Ok(dirs) = root.read_dir() else {
        return BTreeSet::new();
    };
    dirs.flatten()
        .filter_map(|entry| dashboard_name(&entry.path()))
        .collect()
}

/// Later accepted sources win. A different folder cannot claim a bundled name.
pub fn agent_overrides(root: &Path, accepted: &[Value]) -> Vec<(String, PathBuf)> {
    let mut bundled = BTreeSet::new();
    let mut winners: BTreeMap<&str, &Value> = BTreeMap::new();
    for manifest in accepted {
        let Some(name) = key(manifest) else {
            continue;
        };
        if manifest["source"] == "bundled" {
            bundled.insert(name);
        }
        if let Some(previous) = winners.get(name) {
            if previous["source"] == "bundled" && custom(manifest) {
                let prior = path(previous).and_then(Path::file_name);
                let candidate = path(manifest).and_then(Path::file_name);
                if prior.is_some() && candidate.is_some() && prior != candidate {
                    continue;
                }
            }
        }
        winners.insert(name, manifest);
    }
    winners
        .into_iter()
        .filter_map(|(name, winner)| {
            let dir = path(winner)?;
            (custom(winner) && bundled.contains(name) && under(dir, root))
                .then(|| (name.into(), dir.to_owned()))
        })
        .collect()
}

/// Only winners already selected by the dashboard host are eligible.
pub fn dashboard_overrides(
    root: &Path,
    bundled: &BTreeSet<String>,
    selected: &[Value],
) -> Vec<(String, PathBuf)> {
    let mut result: Vec<_> = selected
        .iter()
        .filter_map(|plugin| {
            let name = plugin["name"].as_str()?;
            let dir = Path::new(plugin["_dir"].as_str()?).parent()?;
            (plugin["source"] != "bundled" && bundled.contains(name) && under(dir, root))
                .then(|| (name.to_owned(), dir.to_owned()))
        })
        .collect();
    result.sort();
    result
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Plugin {
        name,
        source,
    }
}

crate::native::inputs::required! {
    Plugin {
        name,
    }
}

crate::native::inputs::checks! {
    Plugin {
        source_is_not_bundled ["source"] ne => "bundled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selected_name_and_discovered_path_must_match() {
        let root = Path::new("local");
        let candidates = [
            json!({"source":"bundled","key":"web/search","path":"shipped/search"}),
            json!({"source":"user","key":"web/search","path":"local/impostor"}),
            json!({"source":"user","key":"web/search","path":"local/search"}),
        ];
        assert!(agent_overrides(root, &candidates[..2]).is_empty());
        assert_eq!(
            agent_overrides(root, &candidates),
            vec![("web/search".into(), PathBuf::from("local/search"))]
        );
        assert!(warn_if_override(&candidates[0], &candidates).is_none());
        assert!(warn_if_override(&candidates[2], &candidates)
            .unwrap()
            .contains("local/search"));
        assert!(!under(Path::new("local/../other/search"), root));
        assert!(!under(Path::new("local2/search"), root));
    }

    #[test]
    fn dashboard_uses_only_selected_entries() {
        let bundled = BTreeSet::from(["panel".to_owned()]);
        let selected = [
            json!({"name":"panel","source":"bundled","_dir":"shipped/panel/dashboard"}),
            json!({"name":"panel","source":"user","_dir":"local/panel/dashboard"}),
        ];
        let entries = dashboard_overrides(Path::new("local"), &bundled, &selected);
        assert_eq!(
            entries,
            vec![("panel".into(), PathBuf::from("local/panel"))]
        );
        assert!(warn_if_dashboard_override(&selected[1], &bundled).is_some());
    }
}
