use super::plugin_catalog::{adopted, match_removed, valid_name};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Bundled,
    User,
    Project,
}

#[derive(Clone, Debug)]
pub struct Manifest {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub path: PathBuf,
    pub source: Source,
    pub requires_plugins: Vec<String>,
    pub provides_tools: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Load,
    LoadNow,
    Defer,
    Provider,
    Skip(&'static str),
}

pub type Winners = BTreeMap<String, Manifest>;

pub fn scan_directory(
    root: &Path,
    source: Source,
    skip: &BTreeSet<String>,
    mut parse: impl FnMut(&Path) -> io::Result<Value>,
) -> io::Result<Vec<Manifest>> {
    let mut result = vec![];
    let mut dirs = vec![(root.to_owned(), String::new())];
    while let Some((parent, prefix)) = dirs.pop() {
        let children = match fs::read_dir(parent) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for child in children {
            let child = child?;
            if !child.file_type()?.is_dir() {
                continue;
            }
            let Ok(id) = child.file_name().into_string() else {
                continue;
            };
            if !valid_name(&id) || id.starts_with("__") || (prefix.is_empty() && skip.contains(&id))
            {
                continue;
            }
            let path = child.path();
            let key = format!("{prefix}{id}");
            let Some(file) = ["plugin.yaml", "plugin.yml", "plugin.json"]
                .iter()
                .map(|f| path.join(f))
                .find(|f| f.is_file() && !f.is_symlink())
            else {
                if prefix.is_empty() {
                    dirs.push((path, format!("{id}/")));
                }
                continue;
            };
            let doc = parse(&file)?;
            let name = doc["name"]
                .as_str()
                .filter(|s| valid_name(s))
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid plugin name"))?;
            let list = |field: &str| -> io::Result<Vec<String>> {
                match doc.get(field) {
                    None | Some(Value::Null) => Ok(vec![]),
                    Some(Value::Array(items)) => items
                        .iter()
                        .map(|item| {
                            item.as_str()
                                .filter(|s| !s.trim().is_empty())
                                .map(str::to_owned)
                                .ok_or_else(|| {
                                    io::Error::new(io::ErrorKind::InvalidData, field.to_string())
                                })
                        })
                        .collect(),
                    _ => Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        field.to_string(),
                    )),
                }
            };
            result.push(Manifest {
                key,
                path,
                source,
                name: name.into(),
                kind: doc["kind"].as_str().unwrap_or("plugin").into(),
                requires_plugins: list("requires_plugins")?,
                provides_tools: list("provides_tools")?,
            });
        }
    }
    result.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(result)
}

/// Supply bundled, user, then explicitly authorized project manifests.
pub fn resolve_manifest_winners(rows: impl IntoIterator<Item = Manifest>) -> Winners {
    let mut winners = Winners::new();
    for m in rows {
        if winners.get(&m.key).is_some_and(|prior| {
            prior.source == Source::Bundled
                && m.source != Source::Bundled
                && prior.path.file_name() != m.path.file_name()
        }) {
            continue;
        }
        winners.insert(m.key.clone(), m);
    }
    winners
}

pub fn listed(m: &Manifest, winners: &Winners, names: &BTreeSet<String>) -> bool {
    names.contains(&m.key) || (!winners.contains_key(&m.name) && names.contains(&m.name))
}

pub fn admitted(m: &Manifest, removed: &[Value]) -> bool {
    (adopted(&m.name)
        || (m.source == Source::Bundled && m.key == "delegation/default" && m.name == "default"))
        && ![&m.key, &m.name]
            .iter()
            .any(|s| match_removed(s, removed).is_some())
}

pub fn gate_manifest(
    m: &Manifest,
    winners: &Winners,
    enabled: &BTreeSet<String>,
    disabled: &BTreeSet<String>,
    removed: &[Value],
) -> Gate {
    let on = listed(m, winners, enabled);
    if listed(m, winners, disabled) {
        return Gate::Skip(if on {
            "both enabled and disabled"
        } else {
            "disabled"
        });
    }
    if !admitted(m, removed) {
        return Gate::Skip("not adopted or withdrawn");
    }
    match m.kind.as_str() {
        "exclusive" => Gate::Skip("category selection required"),
        "model-provider" => Gate::Provider,
        "backend" if m.source == Source::Bundled => Gate::LoadNow,
        "platform" if m.source == Source::Bundled => Gate::Defer,
        _ if on => Gate::Load,
        _ => Gate::Skip("not enabled"),
    }
}

crate::hermes_cli::config::readers! {
    LoadConfig {
        plugins_disabled ["plugins", "disabled"] => [],
        plugins_enabled ["plugins", "enabled"],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ManifestGate {
        action: String,
        enabled: bool => false,
        error: Option<String> => null,
        log: Option<Vec<serde_json::Value>> => null,
    }
}

crate::native::inputs::fields! {
    Metadata {
        summary ["Summary"] => "",
    }
}

#[cfg(test)]
pub(crate) fn sample(key: &str) -> Manifest {
    Manifest {
        key: key.into(),
        name: key.rsplit('/').next().unwrap().into(),
        path: key.into(),
        source: Source::Bundled,
        kind: "plugin".into(),
        requires_plugins: vec![],
        provides_tools: vec![],
    }
}

#[test]
fn disabled_alias_wins_unless_owned_by_another_manifest() {
    let m = sample("web/exa");
    let mut winners = resolve_manifest_winners([m.clone()]);
    let on = BTreeSet::from([m.key.clone()]);
    let off = BTreeSet::from([m.name.clone()]);
    assert_eq!(
        gate_manifest(&m, &winners, &on, &off, &[]),
        Gate::Skip("both enabled and disabled")
    );
    winners.insert("exa".into(), sample("exa"));
    assert_eq!(gate_manifest(&m, &winners, &on, &off, &[]), Gate::Load);
}
