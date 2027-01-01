use super::{
    identity::source_id,
    registry::{admission_error, Manifest},
    validation::{reference, CatalogError},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

pub const MARKER: &str = ".amateras-catalog.json";
pub type Plugins = HashMap<String, Manifest>;
/// Directory winners override installed entry points, including disabled providers.
pub fn installed_plugins(
    entrypoints: impl IntoIterator<Item = Manifest>,
    directories: impl IntoIterator<Item = Manifest>,
) -> Plugins {
    entrypoints
        .into_iter()
        .chain(directories)
        .map(|m| (m.key.clone(), m))
        .collect()
}
pub fn is_catalog_marker(relative: &str) -> bool {
    relative.trim().split(['/', '\\']).any(|p| {
        p.trim_end_matches([' ', '.'])
            .to_lowercase()
            .replace('ſ', "s")
            == MARKER
    })
}
pub fn lock_path(home: &Path) -> PathBuf {
    home.join("skills/.locks/catalog.lock")
}
fn marker_file(root: &Path, directory: &Path) -> Option<PathBuf> {
    let p = directory.join(MARKER);
    if (!p.is_file() && !p.is_symlink())
        || !directory.join("SKILL.md").is_file()
        || directory == root
        || !directory.starts_with(root)
    {
        return None;
    }
    if directory
        .ancestors()
        .skip(1)
        .take_while(|d| *d != root)
        .any(|d| d.join("SKILL.md").is_file())
    {
        return None;
    }
    Some(p)
}
fn parse_marker(raw: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let key = v["plugin_id"].as_str()?;
    let (source, _) = reference(v["identifier"].as_str()?)?;
    let name = source.rsplit('.').next()?;
    if v["schema_version"].as_u64() != Some(1)
        || v["source"] != source
        || source_id(key, name).ok()? != source
    {
        return None;
    }
    if let Some(edits) = v.get("local_edits") {
        if !matches!(edits.as_str(), Some("allow" | "refuse")) {
            return None;
        }
    }
    Some(v)
}
pub fn managed_among(home: &Path, directory: &Path, plugins: &Plugins) -> Option<Value> {
    let marker = marker_file(&home.join("skills"), directory)?;
    let Some(data) = fs::read_to_string(marker)
        .ok()
        .and_then(|raw| parse_marker(&raw))
    else {
        return Some(
            json!({"message":"Unreadable catalog marker. Repair this skill before editing."}),
        );
    };
    let key = data["plugin_id"].as_str()?;
    let owner = plugins.get(key)?;
    (owner.key == key && admission_error(owner).is_empty()).then_some(data)
}
pub use self::managed_among as managed;

fn resolve(path: &Path) -> std::io::Result<PathBuf> {
    let mut result = PathBuf::new();
    for c in std::path::absolute(path)?.components() {
        if c == std::path::Component::ParentDir {
            result.pop();
            continue;
        }
        result.push(c);
        match result.symlink_metadata() {
            Ok(_) => result = result.canonicalize()?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(result)
}
pub fn refuse(
    home: &Path,
    paths: &[PathBuf],
    name: Option<&str>,
    plugins: &Plugins,
) -> Result<(), CatalogError> {
    let root = home.join("skills");
    if !root.is_dir() {
        return Ok(());
    }
    let invalid = |_: std::io::Error| {
        CatalogError::new(
            "ownership_conflict",
            "Could not verify local skill ownership.",
        )
    };
    let targets = paths
        .iter()
        .map(|p| resolve(p))
        .collect::<Result<Vec<_>, _>>()
        .map_err(invalid)?;
    let mut stack = vec![root.clone()];
    let mut seen = HashSet::new();
    while let Some(dir) = stack.pop() {
        let resolved = dir.canonicalize().map_err(invalid)?;
        if dir != root && dir.join("SKILL.md").is_file() {
            let overlaps = targets
                .iter()
                .any(|p| p.starts_with(&resolved) || resolved.starts_with(p));
            let clash =
                name.is_some_and(|n| !n.is_empty() && Path::new(n).file_name() == dir.file_name());
            if overlaps || clash {
                if let Some(data) = managed(home, &dir, plugins) {
                    if let Some(msg) = data["message"].as_str().filter(|s| !s.is_empty()) {
                        if overlaps {
                            return Err(CatalogError::new("ownership_conflict", msg));
                        }
                    } else if clash || data["local_edits"] == "refuse" {
                        return Err(CatalogError::new("ownership_conflict","This skill refuses local writes under its provider policy. Use its catalog action."));
                    }
                }
            }
            continue;
        }
        if !seen.insert(resolved) {
            continue;
        }
        for row in fs::read_dir(&dir).map_err(invalid)? {
            let child = row.map_err(invalid)?;
            if !child.file_name().to_string_lossy().starts_with('.') && child.path().is_dir() {
                stack.push(child.path());
            }
        }
    }
    Ok(())
}
crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        identifier,
        local_edits => "allow",
        plugin_id,
        schema_version,
        source,
    }
    Record {
        local_edits => "allow",
        message,
    }
}

crate::native::inputs::required! {
    Data {
        identifier,
        plugin_id,
        schema_version,
    }
    Record {
        message,
    }
}

crate::native::inputs::checks! {
    Record {
        has_message ["message"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marker_names() {
        assert!(is_catalog_marker("x\\.AMATERAS-CATALOG.JSON. /body"));
        assert!(!is_catalog_marker("foo/.amateras-catalog.json.bak"));
    }
    #[test]
    fn marker_owner() {
        let s = source_id("abc", "a").unwrap();
        let mut v =
            json!({"schema_version":1,"source":s,"plugin_id":"abc","identifier":format!("{s}:y")});
        assert!(parse_marker(&v.to_string()).is_some());
        v["plugin_id"] = json!("b");
        assert!(parse_marker(&v.to_string()).is_none());
    }
}
