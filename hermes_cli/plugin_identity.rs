//! Metadata-only discovery and deterministic ownership of plugin names.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Component, Path, PathBuf},
};
pub type Identity = BTreeSet<String>;
pub const BUNDLED_OWN_DISCOVERY: &[&str] = &[
    "memory",
    "context_engine",
    "model-providers",
    "cron_providers",
    "computer_use",
    "config_backends",
    "secret_store",
];

pub fn is_skipped_plugin_dir(name: &str) -> bool {
    (name.starts_with("__") && name.ends_with("__"))
        || matches!(
            name,
            ".claude-plugin"
                | ".codex-plugin"
                | ".cursor-plugin"
                | ".devin-plugin"
                | ".kimi-plugin"
        )
        || name.starts_with(".install-")
        || name.starts_with(".update-")
}

fn suffix(s: &str) -> bool {
    s.len() == 8
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[allow(clippy::nonminimal_bool)]
pub fn plugin_working_copies(dir: &Path, names: &[&str], home: &Path) -> Identity {
    let mut out = Identity::new();
    for &name in names {
        if name.contains(['/', '\\']) {
            continue;
        }
        let plugins = dir == home.join("plugins");
        let publish = name.strip_prefix(".publish-").is_some_and(suffix);
        if !plugins && !(dir == home && publish) {
            continue;
        }
        let meta = dir.join(name).symlink_metadata().ok();
        let parked = name.strip_prefix(".previous-").is_some_and(|s| {
            s.len() == 32
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        }) || name
            .rsplit_once(".remove-")
            .is_some_and(|(a, b)| a.starts_with('.') && a.len() > 1 && suffix(b));
        if parked
            || publish && meta.as_ref().is_none_or(fs::Metadata::is_file)
            || (name.starts_with(".install-") || name.starts_with(".update-"))
                && meta.as_ref().is_none_or(fs::Metadata::is_dir)
        {
            out.insert(name.to_owned());
        }
    }
    out
}

pub fn tree_key(prefix: &str, dir: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{dir}")
    }
}

pub fn plugin_identity(key: &str, name: &str) -> Identity {
    [key, name]
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn keyed_identity(key: &str, name: &str, keys: &Identity) -> Identity {
    plugin_identity(key, if keys.contains(name) { key } else { name })
}

pub fn plugin_listed(identity: &Identity, entries: &Value) -> bool {
    entries
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|n| identity.contains(n))
}

#[derive(Default)]
pub struct Trees {
    pub keys: BTreeMap<String, (PathBuf, String)>,
    pub unreadable: Vec<PathBuf>,
    pub identities: BTreeMap<PathBuf, Identity>,
}

fn children(path: &Path) -> io::Result<Vec<PathBuf>> {
    let iter = match fs::read_dir(path) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut paths = iter
        .map(|v| v.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

/// read_name returns None for category directories, errors for unreadable manifests.
pub fn installed_trees(
    dir: &Path,
    bundled: &BTreeMap<String, String>,
    read_name: impl Fn(&Path) -> io::Result<Option<String>>,
) -> io::Result<Trees> {
    if dir.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut found = Trees::default();
    let mut pending: Vec<_> = children(dir)?
        .into_iter()
        .rev()
        .map(|p| (p, String::new()))
        .collect();
    while let Some((path, prefix)) = pending.pop() {
        let Some(leaf) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_skipped_plugin_dir(leaf) || path.is_symlink() || !path.is_dir() {
            continue;
        }
        match read_name(&path) {
            Ok(Some(name)) if !name.trim().is_empty() => {
                let key = tree_key(&prefix, leaf, &name);
                if !key.contains('/') && bundled.get(&key).is_some_and(|n| n != leaf) {
                    continue;
                }
                found.keys.insert(key, (path, name));
            }
            Ok(None) if prefix.is_empty() => match children(&path) {
                Ok(list) => pending.extend(list.into_iter().rev().map(|p| (p, leaf.to_owned()))),
                Err(_) => found.unreadable.push(path),
            },
            Err(_) => found.unreadable.push(path),
            _ => {}
        }
    }
    let keys = found.keys.keys().chain(bundled.keys()).cloned().collect();
    for (key, (tree, name)) in &found.keys {
        found
            .identities
            .insert(tree.clone(), keyed_identity(key, name, &keys));
    }
    Ok(found)
}

impl Trees {
    pub fn registry_key(&self, tree: &Path) -> Option<&str> {
        self.keys
            .iter()
            .find(|(_, (p, _))| p == tree)
            .map(|(k, _)| k.as_str())
    }

    pub fn tree_identity(&self, tree: &Path, fallback: &str) -> Identity {
        self.identities.get(tree).cloned().unwrap_or_else(|| {
            plugin_identity(
                tree.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                fallback,
            )
        })
    }

    pub fn path_tree(&self, dir: &Path, entry: &str, installing: Option<&Path>) -> Option<PathBuf> {
        if entry.trim().is_empty() || entry.contains('\\') {
            return None;
        }
        let mut path = dir.to_owned();
        for part in Path::new(entry).components() {
            let Component::Normal(name) = part else {
                return None;
            };
            path.push(name);
            if path.is_symlink() {
                return None;
            }
        }
        if installing == Some(path.as_path())
            || (path.is_dir() && !self.identities.contains_key(&path))
        {
            Some(path)
        } else {
            None
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_BUNDLED_PLUGINS",
        InputType::Text,
        None,
    )]
};

crate::native::patterns::compiled!(
    PARKED_PLUGIN_PATTERN,
    r#"\A(?:\.previous-[0-9a-f]{32}|\..+\.remove-[a-z0-9_]{8})\z"#
);

crate::native::patterns::compiled!(WORKING_FILE_PATTERN, r#"\A(?:\.publish-[a-z0-9_]{8})\z"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        name,
    }
}

pub const MANIFEST_NAMES_MAX: usize = 4096;

crate::native::inputs::required! {
    Shared {
        dirs,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Shared {
        dirs ["dirs"],
    }
}

crate::native::inputs::assign! {
    Shared {
        set_dirs ["dirs"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn real_keys_take_precedence_over_nested_aliases() {
        let identity = keyed_identity("tools/foo", "bar", &Identity::from(["bar".into()]));
        assert!(!plugin_listed(&identity, &json!(["bar"])));
        assert!(plugin_listed(&identity, &json!(["tools/foo"])));
        assert!(Trees::default()
            .path_tree(Path::new("."), "../foo", None)
            .is_none());
        assert!(is_skipped_plugin_dir(".install-abc"));
    }
}
