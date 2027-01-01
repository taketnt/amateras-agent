//! Merge profile-local status phrases without traversing paths outside the profile.
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};
pub type Catalog = BTreeMap<String, Vec<String>>;
fn files(home: &Path, relative: &str) -> Vec<PathBuf> {
    let rel = Path::new(relative.trim());
    if rel.as_os_str().is_empty()
        || rel.is_absolute()
        || rel.components().any(|p| matches!(p, Component::ParentDir))
    {
        return vec![];
    }
    let Ok(root) = home.canonicalize() else {
        return vec![];
    };
    let Ok(path) = root.join(rel).canonicalize() else {
        return vec![];
    };
    if !path.starts_with(&root) {
        return vec![];
    }
    let valid = |p: &Path| {
        p.is_file()
            && !p.is_symlink()
            && p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("yaml") || s.eq_ignore_ascii_case("yml"))
    };
    if valid(&path) {
        return vec![path];
    }
    let mut entries: Vec<_> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| valid(p))
        .collect();
    entries.sort();
    entries
}
fn merge(c: &mut Catalog, section: &Value, inherited: &str) {
    let replace = section["mode"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(inherited)
        .trim()
        .eq_ignore_ascii_case("replace");
    let values = if section["phrases"].is_object() {
        &section["phrases"]
    } else {
        section
    };
    for key in ["status", "generic"] {
        let Some(raw) = values[key].as_array() else {
            continue;
        };
        let mut items = Vec::new();
        for phrase in raw.iter().take(80).filter_map(Value::as_str).map(str::trim) {
            if !phrase.is_empty()
                && phrase.chars().count() <= 160
                && !items.iter().any(|item| item == phrase)
            {
                items.push(phrase.to_owned())
            }
        }
        if items.is_empty() {
            continue;
        }
        let target = c.entry(key.into()).or_default();
        if replace {
            target.clear()
        }
        target.extend(items);
    }
}
pub fn resolve_status_phrase_catalog(
    home: &Path,
    config: &Value,
    platform: &str,
    builtins: &Value,
    mut load: impl FnMut(&Path) -> Option<Value>,
) -> Catalog {
    let mut c = Catalog::from([
        (
            "status".into(),
            vec![
                "still on it".into(),
                "still working through it".into(),
                "waiting for the result".into(),
            ],
        ),
        (
            "generic".into(),
            vec!["on it".into(), "one sec".into(), "checking that now".into()],
        ),
    ]);
    merge(&mut c, builtins, "replace");
    let mut include = |c: &mut Catalog, path: &str, mode: &str| {
        for file in files(home, path) {
            if let Some(doc) = load(&file) {
                merge(c, &doc, mode)
            }
        }
    };
    for path in ["status_phrases.yaml", "status_phrases"] {
        include(&mut c, path, "append")
    }
    let display = &config["display"];
    for section in [display, &display["platforms"][platform]] {
        for key in ["generic_status_phrases", "status_phrases"] {
            let item = &section[key];
            let mode = item["mode"].as_str().unwrap_or("append");
            for k in ["path", "paths"] {
                let v = &item[k];
                for path in v
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_else(|| std::slice::from_ref(v))
                    .iter()
                    .filter_map(Value::as_str)
                {
                    include(&mut c, path, mode)
                }
            }
            merge(&mut c, item, mode);
        }
    }
    c
}
pub fn choose_status_phrase(
    kind: &str,
    catalog: &Catalog,
    recent: &mut Vec<String>,
    draw: usize,
) -> String {
    let key = match kind.trim().to_ascii_lowercase().as_str() {
        "heartbeat" | "waiting" | "long_running" | "status" => "status",
        _ => "generic",
    };
    let fallback = vec!["on it".into(), "one sec".into(), "checking that now".into()];
    let items = [key, "generic"]
        .iter()
        .find_map(|k| catalog.get(*k).filter(|a| !a.is_empty()))
        .unwrap_or(&fallback);
    let fresh: Vec<_> = items.iter().filter(|s| !recent.contains(s)).collect();
    let choice = if fresh.is_empty() {
        &items[draw % items.len()]
    } else {
        fresh[draw % fresh.len()]
    }
    .clone();
    recent.push(choice.clone());
    recent.drain(..recent.len().saturating_sub(6));
    choice
}

pub const ORDERED_YAML_SUFFIXES: &[&str] = &[".yaml", ".yml"];

pub const MAX_CUSTOM_PHRASES_PER_SURFACE: usize = 80;
pub const MAX_PHRASE_CHARS: usize = 160;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        platforms,
    }
    Section {
        phrases,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    PhraseCatalog {
        generic,
    }
}

crate::native::inputs::normalized! {
    Section {
        mode_strip_lower ["mode"] trim_lower true true => "append",
    }
}
