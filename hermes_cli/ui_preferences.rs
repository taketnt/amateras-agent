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
    if !ordinary(path)? {
        return Ok(Snapshot::default());
    }
    let raw = match fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Snapshot::default()),
        Err(e) => return Err(e),
    };
    let doc =
        serde_json::from_slice::<Value>(raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&raw))
            .unwrap_or_default();
    Ok(snapshot(&doc))
}
fn snapshot(doc: &Value) -> Snapshot {
    if !doc.is_object() {
        return Snapshot {
            corrupt: true,
            ..Snapshot::default()
        };
    }
    Snapshot {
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
    }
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

fn validate(changes: &Changes, bases: &Changes) -> Result<(), String> {
    for (k, v) in changes.iter().chain(bases) {
        if ![
            "hermes.desktop.",
            "hermes-desktop-",
            "hermes-onboarding-",
            "amateras.desktop.",
            "amateras-desktop-",
            "amateras-onboarding-",
        ]
        .iter()
        .any(|p| k.starts_with(*p))
            || k.chars().count() > MAX_KEY_CHARS
            || v.as_ref()
                .is_some_and(|s| s.chars().count() > MAX_VALUE_CHARS)
        {
            return Err("unsupported preference key or value".into());
        }
    }
    Ok(())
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
    validate(changes, bases)?;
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
            if next.chars().count() > MAX_VALUE_CHARS {
                return Err("preference too long".into());
            }
            values.insert(k.clone(), next);
        } else {
            values.remove(k);
        }
    }
    if values.len() > MAX_KEYS
        || values
            .iter()
            .map(|(k, v)| k.chars().count() + v.chars().count())
            .sum::<usize>()
            > MAX_TOTAL_CHARS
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

use crate::utils::files::{atomic_json_write_with, WriteOptions};
use std::time::{Duration, Instant};

impl Snapshot {
    /// The corruption marker is internal. A client seeds a missing document
    /// even when its predecessor had to be set aside.
    pub fn response(&self) -> Value {
        let mut result =
            json!({"exists":self.exists,"revision":self.revision,"values":self.values});
        if self.exists {
            result["generation"] = self.generation.as_str().into();
        }
        result
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum WriteError {
    Invalid(String),
    Busy,
}
impl From<io::Error> for WriteError {
    fn from(_: io::Error) -> Self {
        Self::Busy
    }
}

fn sibling(path: &Path, suffix: &str) -> io::Result<PathBuf> {
    let mut name = path
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_os_string();
    name.push(suffix);
    Ok(path.with_file_name(name))
}

fn ordinary(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(io::ErrorKind::InvalidInput.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
fn private_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}
fn private_directory(path: &Path, recursive: bool) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

struct Lease {
    dir: PathBuf,
    token: String,
}
impl Lease {
    fn acquire(path: &Path, token: String) -> io::Result<Self> {
        use std::io::Write;
        let dir = sibling(path, ".lock")?;
        let deadline = Instant::now() + Duration::from_secs_f64(LOCK_WAIT_S);
        loop {
            match private_directory(&dir, false) {
                Ok(()) => break,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    Self::reap(&dir)?;
                    if Instant::now() >= deadline {
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                    std::thread::sleep(Duration::from_secs_f64(LOCK_POLL_S));
                }
                Err(e) => return Err(e),
            }
        }
        let owner = dir.join("owner");
        let result = private_file(&owner).and_then(|mut f| {
            f.write_all(token.as_bytes()).inspect_err(|_| {
                let _ = fs::remove_file(&owner);
            })
        });
        if let Err(e) = result {
            let _ = fs::remove_dir(&dir);
            return Err(e);
        }
        Ok(Self { dir, token })
    }

    // Never walk or recursively delete a lock directory. Check the same
    // directory timestamp and owner again before removing a stale lease.
    fn reap(dir: &Path) -> io::Result<()> {
        let meta = match dir.symlink_metadata() {
            Ok(meta) if meta.is_dir() => meta,
            Ok(_) => return Err(io::ErrorKind::InvalidInput.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let modified = meta.modified()?;
        if modified.elapsed().unwrap_or_default() <= Duration::from_secs_f64(LOCK_STALE_S) {
            return Ok(());
        }
        let owner = dir.join("owner");
        let file = ordinary(&owner)?
            .then(|| fs::File::open(&owner))
            .transpose()?;
        let claim = dir.join("retiring");
        // A reaper can itself exit between linking the owner and removing
        // the claim. Recover only the reserved link of a stale lease.
        if dir.symlink_metadata()?.modified()? != modified {
            return Ok(());
        }
        if ordinary(&claim)? {
            #[cfg(unix)]
            if let Some(file) = &file {
                use std::os::unix::fs::MetadataExt;
                let a = file.metadata()?;
                let b = claim.symlink_metadata()?;
                if (a.dev(), a.ino()) != (b.dev(), b.ino()) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
            }
            if dir.symlink_metadata()?.modified()? != modified {
                return Ok(());
            }
            fs::remove_file(&claim)?;
        }
        if let Some(file) = file {
            // A stale owner must not be removed twice by racing waiters.
            // The extra link prevents a second waiter from retiring this
            // owner while the identity check and unlink are in progress.
            if fs::hard_link(&owner, &claim).is_err() {
                return Ok(());
            }
            let same = || -> io::Result<bool> {
                let original = file.metadata()?;
                let current = claim.symlink_metadata()?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    Ok(original.dev() == current.dev() && original.ino() == current.ino())
                }
                #[cfg(not(unix))]
                {
                    Ok(original.modified()? == current.modified()?
                        && original.len() == current.len())
                }
            };
            if same().unwrap_or(false) {
                let _ = fs::remove_file(&owner);
            }
            let _ = fs::remove_file(claim);
        }
        let _ = fs::remove_dir(dir);
        Ok(())
    }

    fn verify(&self) -> io::Result<()> {
        let owner = self.dir.join("owner");
        if self.dir.symlink_metadata()?.is_dir()
            && ordinary(&owner)?
            && fs::read_to_string(owner)?.trim_start_matches('\u{feff}') == self.token
        {
            return Ok(());
        }
        Err(io::ErrorKind::WouldBlock.into())
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if self.verify().is_ok() {
            let _ = fs::remove_file(self.dir.join("owner"));
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

fn backup(path: &Path, token: &str) -> io::Result<()> {
    let name = sibling(path, &format!(".corrupt-{token}"))?;
    let mut src = fs::File::open(path)?;
    let mut dst = private_file(&name)?;
    if let Err(e) = io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all()) {
        let _ = fs::remove_file(name);
        return Err(e);
    }
    Ok(())
}

pub fn write_preferences(
    path: &Path,
    changes: &Changes,
    bases: &Changes,
    seed: bool,
) -> Result<Snapshot, WriteError> {
    validate(changes, bases).map_err(WriteError::Invalid)?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        private_directory(parent, true)?;
    }
    let (nonce, generation): (String, String) = rusqlite::Connection::open_in_memory()
        .and_then(|db| {
            db.query_row(
                "SELECT lower(hex(randomblob(8))),lower(hex(randomblob(8)))",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .map_err(|_| WriteError::Busy)?;
    let lease = Lease::acquire(path, format!("{}-{nonce}", std::process::id()))?;
    let current = read_preferences(path)?;
    let Some(doc) =
        replacement(&current, changes, bases, seed, &generation).map_err(WriteError::Invalid)?
    else {
        return Ok(current);
    };
    if current.corrupt {
        lease.verify()?;
        backup(path, &nonce)?;
    }
    let verify = || {
        lease.verify()?;
        ordinary(path)?;
        Ok(())
    };
    atomic_json_write_with(
        path,
        &doc,
        &WriteOptions {
            mode: Some(0o600),
            before_replace: Some(&verify),
            ..Default::default()
        },
        false,
        false,
    )?;
    Ok(snapshot(&doc))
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
