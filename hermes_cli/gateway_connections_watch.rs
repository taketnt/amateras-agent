//! Watch local registry edits. Only opaque fingerprints survive a read.
use crate::utils::files::file_signature;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const POLL_INTERVAL_S: f64 = 1.5;
const DIAL_FIELDS: &[&str] = &[
    "kind",
    "url",
    "authMode",
    "org",
    "host",
    "user",
    "port",
    "keyPath",
    "remoteAmaterasPath",
    "remoteProfile",
    "token",
    "headers",
];

type Stamp = (i128, u64, u64);
type Prints = BTreeMap<String, [u8; 32]>;

fn stamp(path: &Path) -> Option<Stamp> {
    let (time, size, ino, _) = file_signature(&path.metadata().ok()?);
    Some((time, size, ino))
}

#[derive(Default)]
pub struct Fingerprints {
    order: Vec<String>,
    prints: Prints,
}

pub fn fingerprints(registry: &Value) -> io::Result<Fingerprints> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid connection registry");
    let mut result = Fingerprints::default();
    for row in registry["connections"].as_array().ok_or_else(invalid)? {
        let id = row["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(invalid)?;
        let mut hash = Sha256::new();
        for &field in DIAL_FIELDS {
            let bytes = serde_json::to_vec(&row[field])?;
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
        if result
            .prints
            .insert(id.into(), hash.finalize().into())
            .is_none()
        {
            result.order.push(id.into());
        }
    }
    Ok(result)
}

#[derive(Default, Debug, PartialEq)]
pub struct Changes {
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    CloseSockets,
    Forget,
    Disconnect,
    CancelSignIn,
}

impl Changes {
    pub fn teardown(&self, mut step: impl FnMut(Action, &str) -> io::Result<()>) -> usize {
        let mut errors = 0;
        let mut apply = |action, id: &String| {
            if step(action, id).is_err() {
                errors += 1;
            }
        };
        for id in self.changed.iter().chain(&self.removed) {
            apply(Action::CloseSockets, id);
        }
        for id in &self.removed {
            apply(Action::Forget, id);
        }
        for action in [Action::Disconnect, Action::CancelSignIn] {
            for id in &self.changed {
                apply(action, id);
            }
        }
        errors
    }
}

pub struct StoreWatch {
    path: PathBuf,
    stamp: Option<Stamp>,
    revision: u64,
    before: Fingerprints,
}

impl StoreWatch {
    pub fn new(path: &Path, read: impl FnOnce(&Path) -> io::Result<Value>) -> io::Result<Self> {
        let stamp = stamp(path);
        let registry = read(path)?;
        Ok(Self {
            path: path.to_owned(),
            stamp,
            revision: revision(&registry)?,
            before: fingerprints(&registry)?,
        })
    }

    pub fn compare(&mut self, registry: &Value) -> io::Result<Changes> {
        let revision = revision(registry)?;
        let next = fingerprints(registry)?;
        let mut delta = Changes::default();
        if revision == self.revision && next.prints == self.before.prints {
            return Ok(delta);
        }
        for id in &self.before.order {
            match next.prints.get(id) {
                None => delta.removed.push(id.clone()),
                Some(digest) if Some(digest) != self.before.prints.get(id) => {
                    delta.changed.push(id.clone());
                }
                _ => {}
            }
        }
        self.revision = revision;
        self.before = next;
        Ok(delta)
    }

    pub fn check(&mut self, read: impl FnOnce(&Path) -> io::Result<Value>) -> io::Result<Changes> {
        let current = stamp(&self.path);
        if current == self.stamp {
            return Ok(Changes::default());
        }
        let changes = self.compare(&read(&self.path)?)?;
        self.stamp = current;
        Ok(changes)
    }
}

fn revision(registry: &Value) -> io::Result<u64> {
    registry["revision"]
        .as_u64()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid connection revision"))
}

/// The caller controls scheduling and cancellation. A busy store is retried.
pub fn watch_store(
    watch: &mut StoreWatch,
    interval: Duration,
    mut wait: impl FnMut(Duration) -> bool,
    mut read: impl FnMut(&Path) -> io::Result<Value>,
    mut step: impl FnMut(Action, &str) -> io::Result<()>,
) {
    while !interval.is_zero() && wait(interval) {
        if let Ok(changes) = watch.check(&mut read) {
            changes.teardown(&mut step);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn change_without_revision_and_failed_step() {
        let old = json!({"revision":3,"connections":[
            {"id":"b","url":"a"},{"id":"a"},{"id":"c","description":"old"}
        ]});
        let next = json!({"revision":3,"connections":[
            {"id":"b","url":"b"},{"id":"c","description":"new"},{"id":"d"}
        ]});
        let mut w = StoreWatch::new(Path::new("unused"), |_| Ok(old)).unwrap();
        let diff = w.compare(&next).unwrap();
        assert_eq!(diff.changed, ["b"]);
        assert_eq!(diff.removed, ["a"]);
        let mut steps = Vec::new();
        let failures = diff.teardown(|action, _| {
            steps.push(action);
            Err(io::Error::other("busy"))
        });
        assert_eq!(failures, 5);
        assert_eq!(steps[2], Action::Forget);
        assert_eq!(w.compare(&next).unwrap(), Changes::default());
    }
}
