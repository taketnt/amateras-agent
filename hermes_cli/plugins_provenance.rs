//! Classify plugin installations from local metadata. No fetch or automatic update.
use serde_json::{Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceClass {
    Git,
    Manual,
    SelfCloned,
    Drift,
}

impl ProvenanceClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::Manual => "manual",
            Self::SelfCloned => "self-cloned",
            Self::Drift => "drift",
        }
    }
}

/// Install records may contain private repository URLs. Do not log raw records.
pub struct Provenance {
    pub name: String,
    pub klass: ProvenanceClass,
    pub path: PathBuf,
    pub row: Option<Value>,
    pub origin_url: Option<String>,
    pub saved_update_url: Option<String>,
}

pub fn read_sidecar_rows(plugins_dir: &Path) -> Map<String, Value> {
    let path = plugins_dir.join(".install-metadata.json");
    if !path.is_file() {
        return Map::new();
    }
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn config_origin(dir: &Path) -> Option<String> {
    let config = dir.join(".git/config");
    if !config.is_file() {
        return None;
    }
    let text = fs::read_to_string(config).ok()?;
    let mut origin = false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.starts_with('[') {
            origin = line == "[remote \"origin\"]";
        } else if origin {
            if let Some(("url", value)) = line.split_once('=').map(|(k, v)| (k.trim(), v)) {
                return nonempty(value);
            }
        }
    }
    None
}

pub fn plugins_provenance(plugins_dir: &Path) -> Vec<Provenance> {
    plugins_provenance_with(plugins_dir, |_, _| None)
}

/// The optional host lookup is a local, read-only Git origin query. A missing
/// executable, timeout or partial checkout falls back to the local config.
pub fn plugins_provenance_with(
    plugins_dir: &Path,
    mut lookup: impl FnMut(&Path, Duration) -> Option<String>,
) -> Vec<Provenance> {
    let mut rows = read_sidecar_rows(plugins_dir);
    let Ok(entries) = plugins_dir.read_dir() else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_string_lossy().into_owned();
            if name.starts_with('.') || !path.is_dir() {
                return None;
            }
            let row = rows.remove(&name).filter(Value::is_object);
            let installed = row
                .as_ref()
                .and_then(Value::as_object)
                .is_some_and(|m| !m.is_empty());
            let klass = match (installed, path.join(".git").exists()) {
                (true, true) => ProvenanceClass::Git,
                (true, false) => ProvenanceClass::Drift,
                (false, true) => ProvenanceClass::SelfCloned,
                (false, false) => ProvenanceClass::Manual,
            };
            let origin_url = if klass == ProvenanceClass::SelfCloned {
                lookup(&path, Duration::from_secs(10))
                    .and_then(|s| nonempty(&s))
                    .or_else(|| config_origin(&path))
            } else {
                None
            };
            let saved_update_url = row
                .as_ref()
                .and_then(|r| r["update_url"].as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            Some(Provenance {
                name,
                klass,
                path,
                row,
                origin_url,
                saved_update_url,
            })
        })
        .collect()
}

crate::native::records::labels! {
    ProvenanceClass {
        Git => "git",
        Manual => "manual",
        SelfCloned => "self-cloned",
        Drift => "drift",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn reconciles_all_four_installation_states() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("amateras-provenance-{}", std::process::id()));
        fs::create_dir(&root)?;
        for name in [".hidden", "a", "b", "c", "d"] {
            fs::create_dir(root.join(name))?;
        }
        fs::create_dir(root.join("a/.git"))?;
        fs::create_dir(root.join("c/.git"))?;
        fs::write(
            root.join("c/.git/config"),
            "[remote \"origin\"]\nurl = local-path\n",
        )?;
        let sidecar = root.join(".install-metadata.json");
        fs::write(
            &sidecar,
            "\u{feff}{\"a\":{\"update_url\":\"feed\"},\"b\":{},\"d\":{\"source\":\"local\"}}",
        )?;
        let rows = plugins_provenance_with(&root, |dir, timeout| {
            assert!(dir.ends_with("c"));
            assert_eq!(timeout, Duration::from_secs(10));
            None
        });
        let classes: Vec<_> = rows.iter().map(|r| r.klass.as_str()).collect();
        assert_eq!(classes, ["git", "manual", "self-cloned", "drift"]);
        assert_eq!(rows[0].saved_update_url.as_deref(), Some("feed"));
        assert_eq!(rows[2].origin_url.as_deref(), Some("local-path"));
        fs::write(&sidecar, [0xff])?;
        assert!(read_sidecar_rows(&root).is_empty());
        fs::remove_dir_all(root)
    }
}
