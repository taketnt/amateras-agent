//! Strict pre-write guard for the local config.yaml. Cache only valid mappings.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

#[derive(PartialEq, Eq)]
struct Version {
    modified: Option<SystemTime>,
    length: u64,
    digest: [u8; 32],
}

#[derive(Default)]
pub struct StrictReadCache {
    entries: Mutex<BTreeMap<PathBuf, (Version, Value)>>,
}

impl StrictReadCache {
    pub fn retire_home(&self, home: &Path) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|path, _| !path.starts_with(home));
    }

    fn hit(&self, path: &Path, version: &Version) -> Option<Value> {
        let entries = self.entries.lock().ok()?;
        let (cached, value) = entries.get(path)?;
        (cached == version).then(|| value.clone())
    }
}

fn refusal(path: &Path, reason: &str, storage: bool) -> String {
    let hint = if storage {
        "Check the path, mount and access permissions."
    } else {
        "Repair the YAML or restore a valid copy from backups/config."
    };
    format!("Refusing to overwrite {}: {reason}. {hint}", path.display())
}

/// Keep the caller's write lock across this check and the eventual replacement.
/// The same parser and schema must be used for the lifetime of a cache.
pub fn require_readable_strict_config(
    cache: &StrictReadCache,
    path: &Path,
    parse: impl FnOnce(&str) -> Result<Value, String>,
) -> Result<Value, String> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
            return Ok(json!({}));
        }
        Err(_) => return Err(refusal(path, "cannot be accessed", true)),
    };
    if !metadata.is_file() {
        return Err(refusal(path, "not a regular file", true));
    }
    let bytes = super::config_backend::snapshot(path)
        .map_err(|_| refusal(path, "cannot be read safely", true))?
        .ok_or_else(|| refusal(path, "file disappeared", true))?;
    let version = Version {
        modified: metadata.modified().ok(),
        length: metadata.len(),
        digest: Sha256::digest(&bytes).into(),
    };
    if let Some(cached) = cache.hit(path, &version) {
        return Ok(cached);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| refusal(path, "invalid UTF-8", false))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    let value = parse(text).map_err(|_| refusal(path, "formatting error", false))?;
    if value.is_null() {
        return Ok(json!({}));
    }
    if !value.is_object() {
        return Err(refusal(path, "top-level YAML must be a mapping", false));
    }
    if let Ok(mut entries) = cache.entries.lock() {
        entries.insert(path.to_owned(), (version, value.clone()));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_parses_are_isolated_and_errors_are_rechecked() -> io::Result<()> {
        let home = std::env::temp_dir().join(format!("amateras-strict-{}", std::process::id()));
        fs::create_dir(&home)?;
        let path = home.join("config.yaml");
        let cache = StrictReadCache::default();
        let calls = std::cell::Cell::new(0);
        let read = || {
            require_readable_strict_config(&cache, &path, |s| {
                calls.set(calls.get() + 1);
                serde_json::from_str(s).map_err(|_| "invalid".to_string())
            })
        };
        assert_eq!(read().unwrap(), json!({}));
        fs::write(&path, r#"{"v":1}"#)?;
        let mut copy = read().unwrap();
        copy["v"] = json!(9);
        assert_eq!(read().unwrap()["v"], 1);
        assert_eq!(calls.get(), 1);
        fs::write(&path, r#"{"v":2}"#)?;
        assert_eq!(read().unwrap()["v"], 2);
        cache.retire_home(&home);
        assert_eq!(read().unwrap()["v"], 2);
        assert_eq!(calls.get(), 3);
        for bad in ["[]", "false", "{"] {
            fs::write(&path, bad)?;
            assert!(read().is_err());
            assert!(read().is_err());
            assert_eq!(fs::read_to_string(&path)?, bad);
        }
        assert_eq!(calls.get(), 9);
        fs::remove_dir_all(home)
    }
}
