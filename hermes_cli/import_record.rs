//! Local import history. Reads tolerate older rows. A damaged journal is
//! never silently overwritten when starting or updating an import.
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
pub const RECORD_NAME: &str = "imports.json";
pub const UNFINISHED_MARKER: &str = ".transfer-unfinished";
const KEPT: usize = 20;

pub fn protected_destination(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if ![RECORD_NAME, "imports.lock", UNFINISHED_MARKER]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
    {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    let dir = if parent.is_absolute() {
        parent.canonicalize().unwrap_or_else(|_| parent.to_owned())
    } else {
        parent.to_owned()
    };
    dir.file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("backups"))
}
pub fn record_path(home: &Path) -> PathBuf {
    home.join("backups").join(RECORD_NAME)
}
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub action_id: Option<String>,
    pub pid: u32,
    pub start_time: Option<i64>,
    pub keep_host: bool,
    pub undo_archive: Option<String>,
    pub exit_code: Option<i64>,
    pub source: Option<String>,
    pub plain_restore_started: bool,
    pub kind: Option<String>,
    pub result: Value,
}
fn optional<T>(v: &Value, read: impl FnOnce(&Value) -> Option<T>) -> Option<Option<T>> {
    if v.is_null() {
        Some(None)
    } else {
        read(v).map(Some)
    }
}
impl Entry {
    pub fn parse(v: &Value) -> Option<Self> {
        let string = |k: &str| optional(&v[k], |s| s.as_str().map(str::to_owned));
        if !v["result"].is_null() && !v["result"].is_object() {
            return None;
        }
        Some(Self {
            action_id: string("action_id")?,
            pid: v["pid"].as_u64()?.try_into().ok()?,
            start_time: optional(&v["start_time"], Value::as_i64)?,
            keep_host: v["keep_host"] == true,
            undo_archive: string("undo_archive")?,
            exit_code: optional(&v["exit_code"], Value::as_i64)?,
            source: string("source")?,
            plain_restore_started: v.get("plain_restore_started").is_none_or(|v| v == true),
            kind: string("kind")?,
            result: v["result"].clone(),
        })
    }
    pub fn value(&self) -> Value {
        json!({"action_id":self.action_id,"pid":self.pid,"start_time":self.start_time,"keep_host":self.keep_host,"undo_archive":self.undo_archive,"exit_code":self.exit_code,"source":self.source,"plain_restore_started":self.plain_restore_started,"kind":self.kind,"result":self.result})
    }
    pub fn outstanding(&self) -> bool {
        if self.kind.as_deref() != Some("profiles") {
            return false;
        }
        let done = self.result["undone"].as_array();
        self.result["created"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r.is_object() && !done.is_some_and(|a| a.contains(&r["name"])))
    }
    pub fn may_replace(&self, live: bool) -> bool {
        live || if self.keep_host {
            self.undo_archive.is_some()
        } else {
            self.plain_restore_started
        }
    }
    pub fn status(&self, live: bool) -> Value {
        let running = self.exit_code.is_none() && live;
        json!({"action_id":self.action_id,"running":running,"exit_code":self.exit_code,"interrupted":!running&&self.exit_code.is_none(),"undo_archive":self.undo_archive})
    }
}
fn read(home: &Path, strict: bool) -> io::Result<Vec<Entry>> {
    let path = record_path(home);
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Ok(m) if m.is_file() => (),
        _ => return Err(io::Error::other("invalid import record")),
    }
    let bytes = fs::read(path)?;
    let raw: Value =
        serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))?;
    let rows = raw
        .as_array()
        .ok_or_else(|| io::Error::other("invalid import history"))?;
    let parsed = rows.iter().filter_map(Entry::parse).collect::<Vec<_>>();
    if strict && parsed.len() != rows.len() {
        return Err(io::Error::other("invalid import entry"));
    }
    Ok(parsed)
}
pub fn read_record(home: &Path) -> Vec<Entry> {
    read(home, false).unwrap_or_default()
}
pub fn find<'a>(rows: &'a [Entry], id: &str) -> Option<&'a Entry> {
    rows.iter()
        .rev()
        .find(|e| e.action_id.as_deref() == Some(id))
}
pub fn retained(rows: &[Entry], live: impl Fn(&Entry) -> bool) -> Vec<Value> {
    let cutoff = rows.len().saturating_sub(KEPT);
    rows.iter()
        .enumerate()
        .filter(|(i, e)| *i >= cutoff || e.outstanding() || live(e))
        .map(|(_, e)| e.value())
        .collect()
}
fn same(left: Option<&str>, right: &str) -> bool {
    left.is_some_and(|s| {
        s == right || matches!((fs::canonicalize(s),fs::canonicalize(right)),(Ok(a),Ok(b))if a==b)
    })
}
pub fn undo_superseded(
    rows: &[Entry],
    archive: &str,
    pending: Option<&str>,
    live: impl Fn(&Entry) -> bool,
) -> bool {
    if !rows
        .iter()
        .any(|e| same(e.undo_archive.as_deref(), archive))
    {
        return false;
    }
    let Some(last) = rows.iter().rev().find(|e| e.may_replace(live(e))) else {
        return false;
    };
    if same(last.undo_archive.as_deref(), archive) {
        return false;
    }
    if last.keep_host
        && last.exit_code != Some(0)
        && !live(last)
        && same(last.source.as_deref(), archive)
    {
        return !pending.is_some_and(|p| {
            same(
                last.undo_archive.as_deref(),
                p.trim_start_matches('\u{feff}').trim(),
            )
        });
    }
    true
}

pub trait Processes: Send + Sync {
    fn start_time(&self, pid: u32) -> Option<i64>;
    fn exists(&self, pid: u32) -> bool;
}
#[derive(Clone)]
pub struct Journal {
    home: PathBuf,
    processes: Arc<dyn Processes>,
}
struct Lock(PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
impl Journal {
    pub fn new(home: PathBuf, processes: Arc<dyn Processes>) -> Self {
        Self { home, processes }
    }
    pub fn live(&self, e: &Entry) -> bool {
        e.exit_code.is_none()
            && match e.start_time {
                Some(start) => self.processes.start_time(e.pid) == Some(start),
                None => self.processes.exists(e.pid),
            }
    }
    pub fn lookup(&self, id: &str) -> Result<Entry, u16> {
        let rows = read(&self.home, true).map_err(|_| 503u16)?;
        find(&rows, id).cloned().ok_or(404)
    }
    pub fn running(&self) -> Result<Option<Entry>, u16> {
        Ok(read(&self.home, true)
            .map_err(|_| 503u16)?
            .into_iter()
            .rev()
            .find(|e| self.live(e)))
    }
    fn transaction<T>(
        &self,
        edit: impl FnOnce(&mut Vec<Entry>) -> Result<T, u16>,
    ) -> Result<T, u16> {
        static LOCAL: Mutex<()> = Mutex::new(());
        let _guard = LOCAL.lock().map_err(|_| 503u16)?;
        let dir = self.home.join("backups");
        fs::create_dir_all(&dir).map_err(|_| 503u16)?;
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(503);
        }
        let lock = dir.join("imports.lock");
        let _file = fs::File::create_new(&lock).map_err(|_| 503u16)?;
        let _cleanup = Lock(lock);
        let mut rows = read(&self.home, true).map_err(|_| 503u16)?;
        let result = edit(&mut rows)?;
        let value = Value::Array(retained(&rows, |e| self.live(e)));
        let opts = WriteOptions {
            mode: Some(0o600),
            fsync: true,
            fsync_dir: true,
            ..Default::default()
        };
        atomic_json_write_with(&record_path(&self.home), &value, &opts, false, true)
            .map_err(|_| 503u16)?;
        Ok(result)
    }
    /// False means the original request was already admitted. Check for a
    /// replay before looking at its upload, which may already be gone.
    pub fn reserve(
        &self,
        id: &str,
        kind: &str,
        source: Option<&str>,
        check: impl FnOnce() -> Result<(), u16>,
    ) -> Result<bool, u16> {
        if id.is_empty() || kind.is_empty() {
            return Err(400);
        }
        self.transaction(|rows| {
            if let Some(old) = find(rows, id) {
                return if old.kind.as_deref() == Some(kind) {
                    Ok(false)
                } else {
                    Err(409)
                };
            }
            if rows.iter().any(|e| self.live(e)) {
                return Err(409);
            }
            check()?;
            let pid = std::process::id();
            rows.push(Entry {
                action_id: Some(id.into()),
                pid,
                start_time: self.processes.start_time(pid),
                keep_host: kind == "restore",
                undo_archive: None,
                exit_code: None,
                source: source.map(str::to_owned),
                plain_restore_started: false,
                kind: Some(kind.into()),
                result: json!({}),
            });
            Ok(true)
        })
    }
    pub fn update(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Entry) -> Result<(), u16>,
    ) -> Result<(), u16> {
        self.transaction(|rows| {
            let e = rows
                .iter_mut()
                .rev()
                .find(|e| e.action_id.as_deref() == Some(id))
                .ok_or(404u16)?;
            edit(e)
        })
    }
    pub fn finish(&self, id: &str, code: i64) -> Result<(), u16> {
        self.update(id, |e| {
            if e.exit_code.is_some() {
                return Err(409);
            }
            e.exit_code = Some(code);
            Ok(())
        })
    }
}
