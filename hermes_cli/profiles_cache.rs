//! Bounded cache for small profile listing projections. Raw configuration reads bypass it.
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

const PROFILE_FILE_CACHE_MAX: usize = 512;

#[derive(Debug, PartialEq, Eq)]
pub struct FileSignature {
    modified: SystemTime,
    length: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(not(unix))]
    created: SystemTime,
}

pub fn profile_file_signature(path: &Path) -> Option<FileSignature> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let stat = path.metadata().ok()?;
    Some(FileSignature {
        modified: stat.modified().ok()?,
        length: stat.len(),
        #[cfg(unix)]
        inode: stat.ino(),
        #[cfg(not(unix))]
        created: stat.created().ok()?,
    })
}

type Entries = HashMap<(PathBuf, String), (FileSignature, Value)>;

#[derive(Default)]
pub struct ProfileFileCache {
    entries: Mutex<Entries>,
}

impl ProfileFileCache {
    pub fn cached_profile_read(
        &self,
        path: &Path,
        kind: &str,
        compute: impl FnOnce() -> Value,
    ) -> Value {
        let Some(signature) = profile_file_signature(path) else {
            return compute();
        };
        let key = (path.to_owned(), kind.to_owned());
        {
            let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((old, value)) = entries.get(&key) {
                if *old == signature {
                    return value.clone();
                }
            }
        }
        let value = compute();
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= PROFILE_FILE_CACHE_MAX {
            entries.clear();
        }
        entries.insert(key, (signature, value.clone()));
        value
    }
}

/// The YAML decoder supplies ISO 8601 for dates and timestamps.
pub fn yaml_scalar_to_json(value: impl ToString, isoformat: Option<&str>) -> Value {
    Value::String(isoformat.map_or_else(|| value.to_string(), str::to_owned))
}

/// A decoder must reject non-finite numbers and non-stringifiable mapping keys.
pub fn json_safe_dumps(value: Option<&Value>) -> String {
    value
        .and_then(|doc| serde_json::to_string(doc).ok())
        .unwrap_or_else(|| "{}".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn cache_tracks_file_replacement_and_kind_and_returns_a_copy() {
        let dir =
            std::env::temp_dir().join(format!("amateras-profile-cache-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("profile.yaml");
        let cache = ProfileFileCache::default();
        let read = |kind: &str, n: i32| cache.cached_profile_read(&path, kind, || json!([n]));
        assert_eq!(read("name", 1), json!([1]));
        assert_eq!(read("name", 2), json!([2]));
        fs::write(&path, "name: test").unwrap();
        let mut copy = read("name", 3);
        copy[0] = json!(0);
        assert_eq!(read("name", 4), json!([3]));
        assert_eq!(read("icon", 5), json!([5]));
        fs::write(&path, "name: renamed").unwrap();
        assert_eq!(read("name", 6), json!([6]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_yaml_projection_does_not_break_listing() {
        assert_eq!(json_safe_dumps(None), "{}");
        let value = yaml_scalar_to_json("fallback", Some("2026-06-01"));
        assert_eq!(json_safe_dumps(Some(&value)), "\"2026-06-01\"");
    }
}
