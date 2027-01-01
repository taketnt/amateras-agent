//! Parsed entries for a single shipped catalog. Callers must compare the file
//! signature before using an adopted parse.
use crate::amateras_constants::get_amateras_home;
use crate::utils::files::atomic_write_text;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const STORE_NAME: &str = "plugin-catalog-parsed.json";
const FORMAT: u64 = 1;
pub type Cache = BTreeMap<PathBuf, (Vec<Value>, Value)>;
type Signatures = BTreeMap<PathBuf, Vec<Value>>;

pub fn store_path() -> Result<PathBuf, String> {
    let home = get_amateras_home()?;
    let root = home
        .parent()
        .filter(|p| p.ends_with("profiles"))
        .and_then(Path::parent)
        .filter(|p| {
            p.ends_with(".amateras")
                || ["config.yaml", ".env", "state.db"]
                    .iter()
                    .any(|name| p.join(name).is_file())
        })
        .unwrap_or(&home);
    Ok(root.join("cache").join(STORE_NAME))
}

fn read(root: &Path, target: &Path) -> Cache {
    let Some(doc) = fs::read(target)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        return Cache::new();
    };
    if doc["format"] != FORMAT || doc["root"].as_str() != root.to_str() || root.to_str().is_none() {
        return Cache::new();
    }
    let mut held = Cache::new();
    for (name, entry) in doc["files"].as_object().into_iter().flatten() {
        if name.contains(['/', '\\', ':', '\0']) || matches!(name.as_str(), "" | "." | "..") {
            continue;
        }
        if let Some([Value::Array(sig), value]) = entry.as_array().map(Vec::as_slice) {
            held.insert(root.join(name), (sig.clone(), value.clone()));
        }
    }
    held
}

fn signatures(items: &Cache) -> Signatures {
    items
        .iter()
        .map(|(path, (sig, _))| (path.clone(), sig.clone()))
        .collect()
}

#[derive(Default)]
pub struct CatalogStore {
    known: Mutex<BTreeMap<(PathBuf, PathBuf), Signatures>>,
}

impl CatalogStore {
    pub fn adopt(&self, root: &Path, target: &Path, cache: &mut Cache) {
        let Ok(mut known) = self.known.lock() else {
            return;
        };
        let key = (target.to_owned(), root.to_owned());
        if known.contains_key(&key) {
            return;
        }
        let held = read(root, target);
        known.insert(key, signatures(&held));
        for (path, item) in held {
            cache.entry(path).or_insert(item);
        }
    }

    /// Persistence is best effort. A failed cache write does not stop catalog loading.
    pub fn save(&self, root: &Path, target: &Path, items: &Cache) -> bool {
        let Ok(mut known) = self.known.lock() else {
            return false;
        };
        let key = (target.to_owned(), root.to_owned());
        let current = signatures(items);
        if known.get(&key) == Some(&current) {
            return false;
        }
        known.insert(key, current);
        let (Some(dir), Some(root_str)) = (target.parent(), root.to_str()) else {
            return false;
        };
        let mut files = json!({});
        for (path, item) in items {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if path.parent() == Some(root) {
                    files[name] = json!(item);
                }
            }
        }
        let doc = json!({"format":FORMAT,"root":root_str,"files":files});
        fs::create_dir_all(dir)
            .and_then(|_| atomic_write_text(target, &doc.to_string()))
            .is_ok()
    }
}

static STORE: CatalogStore = CatalogStore {
    known: Mutex::new(BTreeMap::new()),
};

pub fn adopt(root: &Path, cache: &mut Cache) {
    if let Ok(path) = store_path() {
        STORE.adopt(root, &path, cache);
    }
}

pub fn save(root: &Path, items: &Cache) {
    if let Ok(path) = store_path() {
        STORE.save(root, &path, items);
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Doc {
        files,
        format,
        root,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_signatures_and_existing_entries() {
        let root = std::env::temp_dir().join(format!("amateras-catalog-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let target = root.join(STORE_NAME);
        let path = root.join("x.yaml");
        let items = Cache::from([(path.clone(), (vec![json!(1)], json!({"x":2})))]);
        let store = CatalogStore::default();
        assert!(store.save(&root, &target, &items));
        assert!(!store.save(&root, &target, &items));
        assert_eq!(read(&root, &target), items);
        assert!(read(&root.join("other"), &target).is_empty());
        let mut newer = Cache::from([(path.clone(), (vec![], json!(3)))]);
        CatalogStore::default().adopt(&root, &target, &mut newer);
        assert_eq!(newer[&path].1, 3);
        fs::remove_file(target).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
