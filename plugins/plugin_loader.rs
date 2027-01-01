//! Metadata-only discovery. Listing a directory never executes plugin code.
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
pub fn user_plugins_dir() -> Option<PathBuf> {
    Some(
        crate::amateras_constants::get_amateras_home()
            .ok()?
            .join("plugins"),
    )
}
pub fn plugin_child_dir(root: &Path, name: &str) -> Option<PathBuf> {
    (name.len() <= 64
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)))
    .then(|| root.join(name))
}
pub fn is_direct_child(path: &Path, root: &Path) -> bool {
    if path.parent() != Some(root) || path.is_symlink() {
        return false;
    }
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(p), Ok(dir)) => p.parent() == Some(dir.as_path()),
        _ => false,
    }
}
pub fn iter_plugin_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return vec![];
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            is_direct_child(p, root)
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| !n.starts_with(['_', '.']))
                && p.is_dir()
                && p.join("__init__.rs").is_file()
        })
        .collect();
    paths.sort();
    paths
}
#[derive(Default)]
pub struct PluginChoice {
    pub selected: String,
    pub enabled: BTreeSet<String>,
    pub disabled: BTreeSet<String>,
}
impl PluginChoice {
    pub fn is_disabled(&self, spellings: &[&str]) -> bool {
        spellings.iter().any(|s| self.disabled.contains(*s))
    }
    pub fn allows_import(&self, name: &str, aliases: &[&str]) -> bool {
        !name.is_empty()
            && !self.disabled.contains(name)
            && !self.is_disabled(aliases)
            && (self.selected == name
                || self.enabled.contains(name)
                || aliases.iter().any(|n| self.enabled.contains(*n)))
    }
}
pub fn read_plugin_choice(config: &Value, path: &[&str], builtins: &[&str]) -> PluginChoice {
    let selected = path
        .iter()
        .try_fold(config, |v, key| v.get(*key))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let names = |k: &str| {
        config["plugins"][k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    PluginChoice {
        selected: if path.is_empty() || builtins.contains(&selected) {
            String::new()
        } else {
            selected.to_owned()
        },
        enabled: names("enabled"),
        disabled: names("disabled"),
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PluginChoice {
        selected => "",
        enabled => [],
        disabled => [],
    }
}

crate::native::patterns::compiled!(
    PLUGIN_NAME_PATTERN,
    r#"\A(?:^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$)\z"#
);

pub const CONCURRENT_LOAD_WAIT_SECS: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        description => "",
    }
}
