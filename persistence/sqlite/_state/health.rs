//! Process-local first structural fault per canonical database path.
use super::{
    common::canonical,
    errors::{classify_persistence_error, is_malformed_schema_error},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
};
pub const STORAGE_OK: &str = "ok";
pub const STORAGE_CORRUPT: &str = "corrupt";
static CORRUPT: LazyLock<Mutex<HashMap<PathBuf, String>>> = LazyLock::new(Default::default);
fn faults() -> MutexGuard<'static, HashMap<PathBuf, String>> {
    CORRUPT.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn is_structural_corruption_error(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(..))
        && !is_malformed_schema_error(e)
        && classify_persistence_error(e) == "corrupt"
}
pub fn mark_storage_corrupt(path: &Path, reason: impl ToString) {
    let key = canonical(path);
    let reason = reason.to_string();
    faults().entry(key).or_insert(reason);
}
pub fn note_storage_error(path: &Path, e: &rusqlite::Error) -> bool {
    if !is_structural_corruption_error(e) {
        return false;
    }
    mark_storage_corrupt(path, e);
    true
}
pub fn storage_state(path: &Path) -> &'static str {
    if faults().is_empty() {
        return STORAGE_OK;
    }
    let key = canonical(path);
    if faults().contains_key(&key) {
        STORAGE_CORRUPT
    } else {
        STORAGE_OK
    }
}
pub fn storage_corrupt_reason(path: &Path) -> Option<String> {
    let key = canonical(path);
    faults().get(&key).cloned()
}
pub fn reset_storage_state(path: Option<&Path>) {
    if let Some(p) = path {
        let key = canonical(p);
        faults().remove(&key);
    } else {
        faults().clear()
    }
}
