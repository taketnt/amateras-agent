use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

pub type Changes = BTreeMap<String, Option<String>>;
pub type Values = BTreeMap<String, String>;

pub fn store_path(root: Option<&Path>) -> Result<PathBuf, String> {
    let root = match root {
        Some(path) => path.to_owned(),
        None => {
            let home = crate::amateras_constants::get_amateras_home()?;
            home.parent()
                .filter(|p| {
                    p.file_name().is_some_and(|s| {
                        s.to_str()
                            .is_some_and(|s| s.eq_ignore_ascii_case("profiles"))
                    })
                })
                .and_then(Path::parent)
                .unwrap_or(&home)
                .to_owned()
        }
    };
    Ok(root.join("ui-preferences.json"))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub exists: bool,
    pub corrupt: bool,
    pub generation: String,
    pub revision: u64,
    pub values: Values,
}

pub fn read_preferences(path: &Path) -> io::Result<Snapshot> {
    let raw = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Snapshot::default()),
        Err(e) => return Err(e),
    };
    let doc = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).unwrap_or_default();
    if !doc.is_object() {
        return Ok(Snapshot {
            corrupt: true,
            ..Snapshot::default()
        });
    }
    Ok(Snapshot {
        exists: true,
        corrupt: false,
        revision: doc["revision"].as_u64().unwrap_or_default(),
        generation: doc["generation"].as_str().unwrap_or_default().into(),
        values: doc["values"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
            .collect(),
    })
}

fn merge_list(base: &[Value], theirs: &[Value], mine: &[Value]) -> Vec<Value> {
    let keys = |items: &[Value]| items.iter().map(Value::to_string).collect::<HashSet<_>>();
    let original = keys(base);
    let remote = keys(theirs);
    let local = keys(mine);
    let reordered = |items: &[Value], present: &HashSet<String>| {
        items
            .iter()
            .filter(|v| original.contains(&v.to_string()))
            .ne(base.iter().filter(|v| present.contains(&v.to_string())))
    };
    let (first, second) = if reordered(theirs, &remote) && !reordered(mine, &local) {
        (theirs, mine)
    } else {
        (mine, theirs)
    };
    let mut merged: Vec<_> = first
        .iter()
        .filter(|v| {
            let k = v.to_string();
            !original.contains(&k) || remote.contains(&k) && local.contains(&k)
        })
        .cloned()
        .collect();
    let kept = keys(&merged);
    merged.extend(
        second
            .iter()
            .filter(|v| {
                let k = v.to_string();
                !kept.contains(&k) && !original.contains(&k)
            })
            .cloned(),
    );
    merged
}

fn rebase(base: Option<&str>, theirs: Option<&str>, mine: &str) -> Option<String> {
    if base == theirs {
        return None;
    }
    let mine: Value = serde_json::from_str(mine).ok()?;
    let parse = |s: Option<&str>| match s {
        Some(s) => serde_json::from_str::<Value>(s).ok(),
        None if mine.is_array() => Some(json!([])),
        None => Some(json!({})),
    };
    let base = parse(base)?;
    let theirs = parse(theirs)?;
    if let Some(items) = mine.as_array() {
        return Some(
            Value::Array(merge_list(base.as_array()?, theirs.as_array()?, items)).to_string(),
        );
    }
    let mut result = theirs.as_object()?.clone();
    let old = base.as_object()?;
    let edits = mine.as_object()?;
    for k in old.keys().chain(edits.keys()) {
        if old.get(k) != edits.get(k) {
            if let Some(v) = edits.get(k) {
                result.insert(k.clone(), v.clone());
            } else {
                result.remove(k);
            }
        }
    }
    Some(Value::Object(result).to_string())
}

/// Prepare a replacement under the host's store lock. The host must back up
/// corrupt snapshots, supply a fresh generation and check ownership before rename.
pub fn replacement(
    current: &Snapshot,
    changes: &Changes,
    bases: &Changes,
    seed: bool,
    generation: &str,
) -> Result<Option<Value>, String> {
    for (k, v) in changes.iter().chain(bases) {
        if ![
            "amateras.desktop.",
            "amateras-desktop-",
            "amateras-onboarding-",
        ]
        .iter()
        .any(|p| k.starts_with(*p))
            || k.chars().count() > 256
            || v.as_ref().is_some_and(|s| s.chars().count() > 262_144)
        {
            return Err("unsupported preference key or value".into());
        }
    }
    let mut values = current.values.clone();
    for (k, v) in changes {
        if seed && (values.contains_key(k) || v.is_none()) {
            continue;
        }
        if let Some(raw) = v {
            let next = if seed {
                None
            } else {
                bases
                    .get(k)
                    .and_then(|b| rebase(b.as_deref(), values.get(k).map(String::as_str), raw))
            }
            .unwrap_or_else(|| raw.clone());
            if next.chars().count() > 262_144 {
                return Err("preference too long".into());
            }
            values.insert(k.clone(), next);
        } else {
            values.remove(k);
        }
    }
    if values.len() > 512
        || values
            .iter()
            .map(|(k, v)| k.chars().count() + v.chars().count())
            .sum::<usize>()
            > 2_097_152
    {
        return Err("preferences store is full".into());
    }
    if values == current.values {
        return Ok(None);
    }
    let revision = current.revision.checked_add(1).ok_or("revision overflow")?;
    let id = if current.generation.is_empty() {
        generation
    } else {
        current.generation.as_str()
    };
    if id.is_empty() {
        return Err("missing generation".into());
    }
    Ok(Some(
        json!({"version":1,"generation":id,"revision":revision,"values":values}),
    ))
}

crate::native::failure::named! {
    PreferencesError: ["ValueError", "Exception"],
    PreferencesBusy: ["RuntimeError", "Exception"],
}

pub const MAX_KEY_CHARS: usize = 256;
pub const MAX_VALUE_CHARS: usize = 256 * 1024;
pub const MAX_KEYS: usize = 512;
pub const MAX_TOTAL_CHARS: usize = 2 * 1024 * 1024;
pub const LOCK_WAIT_S: f64 = 3.0;
pub const LOCK_STALE_S: f64 = 10.0;
pub const LOCK_POLL_S: f64 = 0.02;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        generation,
    }
}

crate::native::inputs::required! {
    Current {
        exists,
        revision,
        values,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Doc {
        generation,
        revision,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_edits_preserve_other_fields_and_deletions() {
        let value = rebase(Some(r#"{"a":1}"#), Some(r#"{"a":1,"b":2}"#), r#"{"a":3}"#).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&value).unwrap(),
            json!({"a":3,"b":2})
        );
        assert_eq!(
            rebase(Some("[1,2]"), Some("[2,3]"), "[1,2,4]").unwrap(),
            "[2,4,3]"
        );
    }

    #[test]
    fn seed_only_fills_absent_keys() {
        let key = "amateras.desktop.theme".to_owned();
        let state = Snapshot {
            values: Values::from([(key.clone(), "light".into())]),
            ..Snapshot::default()
        };
        let changes = Changes::from([(key, Some("dark".into()))]);
        assert!(replacement(&state, &changes, &Changes::new(), true, "g")
            .unwrap()
            .is_none());
    }
}
