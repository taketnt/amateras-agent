//! Restore existing active watches only. No prompts are created here.
use super::run_idle_gates::WatchedStores;
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
pub fn watched_homes(default: &Path, profiles: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    std::iter::once(default.to_owned())
        .chain(profiles.iter().cloned())
        .filter(|p| seen.insert(p.clone()))
        .collect()
}
pub struct Watch {
    pub session_key: String,
    pub session_id: String,
    pub origin: Value,
    pub suspended: bool,
    pub home: PathBuf,
}
pub fn restore_heartbeat_watches(
    stores: &mut WatchedStores,
    homes: &[PathBuf],
    list: impl FnOnce() -> Vec<Watch>,
    mut active: impl FnMut(&Watch) -> bool,
    mut current_id: impl FnMut(&str) -> Option<String>,
    mut register: impl FnMut(Watch),
) -> usize {
    let mut wanted = HashSet::new();
    let mut scan_all = false;
    for home in homes {
        match stores.watched_heartbeat_ids(home) {
            Some(ids) => wanted.extend(ids),
            None => scan_all = true,
        }
    }
    if !scan_all && wanted.is_empty() {
        return 0;
    }
    let candidates: Vec<_> = list()
        .into_iter()
        .filter(|w| {
            !w.suspended
                && !w.origin.is_null()
                && !w.session_id.is_empty()
                && homes.contains(&w.home)
                && (scan_all || wanted.contains(&w.session_id))
                && active(w)
        })
        .collect();
    let mut restored = 0;
    for w in candidates {
        if current_id(&w.session_key).as_deref() == Some(w.session_id.as_str()) {
            register(w);
            restored += 1;
        }
    }
    restored
}
