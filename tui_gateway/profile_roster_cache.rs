//! Per-reader cache for derived roster fields. Never used by configuration writers.
use crate::utils::files::{file_signature, mtime_is_racy, FileSignature};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Reader {
    pub subject: String,
    pub profile: String,
    pub generation: u64,
    pub operator: bool,
}

type Key = (PathBuf, Reader);
type Stamp = Vec<FileSignature>;
const CAPACITY: usize = 512;
#[derive(Default)]
struct Memo(HashMap<Key, (Stamp, Value)>);

fn signature(home: &Path, store: bool) -> Option<Stamp> {
    let file = home.join(if store { "state.db" } else { "profile.yaml" });
    let meta = fs::symlink_metadata(file).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut stamp = vec![file_signature(&meta)];
    if store {
        match fs::symlink_metadata(home.join("state.db-wal")) {
            Ok(m) if m.is_file() => {
                if m.len() != 0 {
                    stamp.push(file_signature(&m));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return None,
        }
        if stamp.iter().any(|s| mtime_is_racy(s.0)) {
            return None;
        }
    }
    Some(stamp)
}

impl Memo {
    fn get(
        &mut self,
        home: &Path,
        reader: &Reader,
        store: bool,
        compute: impl FnOnce() -> Option<Value>,
    ) -> Option<Value> {
        let key = (home.to_owned(), reader.clone());
        let Some(before) = signature(home, store) else {
            self.0.remove(&key);
            return compute();
        };
        if let Some((stamp, fields)) = self.0.get(&key) {
            if *stamp == before {
                return Some(fields.clone());
            }
        }
        self.0.remove(&key);
        let fields = compute()?;
        // A write during a read must not prime the next poll.
        if signature(home, store).as_ref() == Some(&before) {
            if self.0.len() >= CAPACITY {
                self.0.clear();
            }
            self.0.insert(key, (before, fields.clone()));
        }
        Some(fields)
    }
}

#[derive(Default)]
pub struct RosterCache {
    sessions: Memo,
    metadata: Memo,
}
impl RosterCache {
    pub fn sessions(
        &mut self,
        home: &Path,
        reader: &Reader,
        compute: impl FnOnce() -> Option<Value>,
    ) -> Option<Value> {
        self.sessions.get(home, reader, true, compute)
    }
    pub fn metadata(
        &mut self,
        home: &Path,
        reader: &Reader,
        compute: impl FnOnce() -> Option<Value>,
    ) -> Option<Value> {
        self.metadata.get(home, reader, false, compute)
    }
}
