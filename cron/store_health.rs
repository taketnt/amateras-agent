//! Track write failures per physical cron directory. A saved scan closes
//! the recovery window, never a probe alone.
use super::{
    job_definition::JobStore,
    jobs_time::{now_epoch, utc_iso},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, UNIX_EPOCH},
};

pub const PROBE_INTERVAL_SECONDS: u64 = 60;
pub const LOW_FREE_BYTES: u64 = 100 << 20;
pub const FIX_HINT: &str = "Free disk space, remount read-write, or fix permissions on {store}";

pub fn is_unwritable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied
            | io::ErrorKind::ReadOnlyFilesystem
            | io::ErrorKind::StorageFull
            | io::ErrorKind::QuotaExceeded
    )
}
pub fn describe_error(error: &io::Error) -> String {
    let code = match error.kind() {
        io::ErrorKind::ReadOnlyFilesystem => "EROFS",
        io::ErrorKind::PermissionDenied if error.raw_os_error() == Some(1) => "EPERM",
        io::ErrorKind::PermissionDenied => "EACCES",
        io::ErrorKind::StorageFull => "ENOSPC",
        io::ErrorKind::QuotaExceeded => "EDQUOT",
        _ => return error.to_string(),
    };
    format!("{code}: {error}")
}
fn report_fields(store: &Path, error: &str, since: Option<f64>) -> Value {
    json!({"store":store.to_string_lossy(),"error":error,
        "since":since.map(|s|utc_iso(s.floor())).unwrap_or_else(||"unknown".into()),
        "fix":FIX_HINT.replace("{store}",&store.to_string_lossy())})
}
fn key(dir: &Path) -> PathBuf {
    dir.canonicalize()
        .or_else(|_| std::path::absolute(dir))
        .unwrap_or_else(|_| dir.to_owned())
}
pub fn store_key(home: &Path) -> PathBuf {
    key(&home.join("cron"))
}

#[derive(Clone, Debug)]
pub struct StoreDegraded {
    pub store: PathBuf,
    pub since: f64,
    pub error: String,
    pub recovered_at: Option<f64>,
    pub sites: HashSet<String>,
    skipped: HashSet<(Option<String>, Option<String>)>,
    last_probe: Option<Instant>,
}
impl StoreDegraded {
    pub fn skipped_runs(&self) -> usize {
        self.skipped.len()
    }
    pub fn notice_fields(&self) -> Value {
        let mut v = report_fields(&self.store, &self.error, Some(self.since));
        v["skipped"] = json!(self.skipped_runs());
        v
    }
    fn skip(&mut self, jobs: &[Value]) {
        self.skipped.extend(jobs.iter().map(|j| {
            (
                j["id"].as_str().map(str::to_owned),
                j["next_run_at"].as_str().map(str::to_owned),
            )
        }));
    }
    fn throttled(&self) -> bool {
        self.last_probe
            .is_some_and(|last| last.elapsed() < Duration::from_secs(PROBE_INTERVAL_SECONDS))
    }
}
pub type Listener = Arc<dyn Fn(&str, &StoreDegraded) + Send + Sync>;
#[derive(Default)]
struct State {
    degraded: HashMap<PathBuf, StoreDegraded>,
    recovered: HashMap<PathBuf, StoreDegraded>,
    listener: Option<Listener>,
}
#[derive(Default)]
pub struct StoreHealth(Mutex<State>);

fn notify(listener: Option<Listener>, transition: &str, record: &StoreDegraded) {
    if let Some(handler) = listener {
        let _ =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler(transition, record)));
    }
}
impl StoreHealth {
    pub fn set_transition_listener(&self, listener: Option<Listener>) {
        self.0.lock().unwrap().listener = listener;
    }
    pub fn note_unwritable(
        &self,
        dir: &Path,
        error: &io::Error,
        consequence: &str,
        site: &str,
        jobs: &[Value],
    ) {
        let store = key(dir);
        let mut state = self.0.lock().unwrap();
        let entered = !state.degraded.contains_key(&store);
        let since = state
            .recovered
            .remove(&store)
            .map_or_else(now_epoch, |r| r.since);
        let record = state
            .degraded
            .entry(store.clone())
            .or_insert_with(|| StoreDegraded {
                store,
                since,
                error: String::new(),
                recovered_at: None,
                sites: HashSet::new(),
                skipped: HashSet::new(),
                last_probe: None,
            });
        let new_site = record.sites.insert(site.to_owned());
        if matches!(site, "advance" | "claim") || record.last_probe.is_some() {
            record.last_probe = Some(Instant::now());
        }
        record.error = describe_error(error);
        record.skip(jobs);
        if entered || new_site {
            eprintln!(
                "Cron store {:?} unwritable ({}). {consequence}",
                record.store, record.error
            );
        }
        if entered {
            let snapshot = record.clone();
            let listener = state.listener.clone();
            drop(state);
            notify(listener, "unwritable", &snapshot);
        }
    }
    pub fn note_writable(&self, dir: &Path) {
        let k = key(dir);
        let mut state = self.0.lock().unwrap();
        let Some(mut row) = state.degraded.remove(&k) else {
            return;
        };
        row.recovered_at = Some(now_epoch());
        state.recovered.insert(k, row.clone());
        let listener = state.listener.clone();
        drop(state);
        notify(listener, "recovered", &row);
    }
    pub fn degraded_record(&self, dir: &Path) -> Option<StoreDegraded> {
        let k = key(dir);
        self.0.lock().unwrap().degraded.get(&k).cloned()
    }
    pub fn degraded_records(&self) -> Vec<StoreDegraded> {
        self.0.lock().unwrap().degraded.values().cloned().collect()
    }
    pub fn forget_stores(&self, stores: &HashSet<PathBuf>) {
        let mut state = self.0.lock().unwrap();
        for k in stores {
            state.degraded.remove(k);
            state.recovered.remove(k);
        }
    }
    pub fn outage_covers(&self, dir: &Path, due: f64, grace: f64) -> bool {
        let k = key(dir);
        let state = self.0.lock().unwrap();
        state
            .degraded
            .get(&k)
            .or_else(|| state.recovered.get(&k))
            .is_some_and(|r| r.since <= due + grace && r.recovered_at.is_none_or(|end| due <= end))
    }
    pub fn end_recovery_window(&self, dir: &Path) {
        let k = key(dir);
        self.0.lock().unwrap().recovered.remove(&k);
    }
    pub fn dispatch_blocked(&self, dir: &Path, jobs: &[Value]) -> bool {
        let k = key(dir);
        {
            let mut state = self.0.lock().unwrap();
            let Some(record) = state.degraded.get_mut(&k) else {
                return false;
            };
            if record.last_probe.is_none() {
                return false;
            }
            if record.throttled() {
                record.skip(jobs);
                return true;
            }
            record.last_probe = Some(Instant::now());
        }
        if let Err(error) = probe_store(dir) {
            if let Some(record) = self.0.lock().unwrap().degraded.get_mut(&k) {
                record.error = describe_error(&error);
                record.skip(jobs);
                return true;
            }
        }
        false
    }
    pub fn recheck_idle(&self, store: &impl JobStore) {
        let dir = store.cron_dir();
        let k = key(dir);
        {
            let mut state = self.0.lock().unwrap();
            let Some(record) = state.degraded.get_mut(&k) else {
                return;
            };
            if record.throttled() {
                return;
            }
            record.last_probe = Some(Instant::now());
        }
        let result = probe_store(dir)
            .map_err(|e| describe_error(&e))
            .and_then(|_| {
                let _guard = store.lock_jobs(None)?;
                store.save_jobs(&store.load_jobs()?)
            });
        match result {
            Ok(()) => self.note_writable(dir),
            Err(e) => {
                if let Some(record) = self.0.lock().unwrap().degraded.get_mut(&k) {
                    record.error = e;
                }
            }
        }
    }
}

pub fn probe_report(dir: &Path) -> Option<Value> {
    let error = probe_store(dir).err()?;
    let since = dir
        .join("jobs.json")
        .metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64());
    Some(report_fields(dir, &describe_error(&error), since))
}

/// The disk-capacity probe is supplied by the host. No subprocess is spawned.
pub fn free_bytes(path: &Path, capacity: impl FnOnce(&Path) -> io::Result<u64>) -> Option<u64> {
    capacity(path).ok()
}

pub fn probe_store(dir: &Path) -> io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    let jobs = dir.join("jobs.json");
    let mut remaining = jobs.metadata().map_or(0, |m| m.len()).saturating_add(4096);
    for path in [&jobs, &dir.join(".tick.lock")] {
        if path.try_exists()? {
            if !path.metadata()?.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "expected regular cron file",
                ));
            }
            OpenOptions::new().write(true).open(path)?;
        }
    }
    let root = jobs
        .canonicalize()
        .ok()
        .and_then(|p| p.parent().map(Path::to_owned))
        .unwrap_or_else(|| dir.to_owned());
    let path = root.join(format!(
        ".probe_{:016x}",
        RandomState::new().hash_one(&jobs)
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&path)?;
    let bytes = [0; 65536];
    let result = (|| -> io::Result<()> {
        while remaining > 0 {
            let n = remaining.min(bytes.len() as u64) as usize;
            f.write_all(&bytes[..n])?;
            remaining -= n as u64;
        }
        f.sync_all()
    })();
    drop(f);
    let _ = fs::remove_file(path);
    result
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        id,
        next_run_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn count_distinct_skipped_slots_and_keep_unsaved_recovery() {
        let health = StoreHealth::default();
        let dir = Path::new(".");
        let err = io::Error::from(io::ErrorKind::PermissionDenied);
        let job = json!({"id":"x","next_run_at":"a"});
        health.note_unwritable(dir, &err, "skip", "advance", std::slice::from_ref(&job));
        assert!(health.dispatch_blocked(dir, &[job]));
        let row = health.degraded_record(dir).unwrap();
        assert_eq!(row.skipped_runs(), 1);
        health.note_writable(dir);
        assert!(health.outage_covers(dir, row.since, 120.0));
        health.note_unwritable(dir, &err, "retry", "save", &[]);
        assert_eq!(health.degraded_record(dir).unwrap().since, row.since);
        health.note_writable(dir);
        health.end_recovery_window(dir);
        assert!(!health.outage_covers(dir, row.since, 120.0));
    }
    #[test]
    fn probe_cleans_up_and_preserves_existing_file() {
        let dir = std::env::temp_dir().join(format!(
            "aa-probe-{:x}",
            RandomState::new().hash_one("test")
        ));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("jobs.json"), b"[]").unwrap();
        probe_store(&dir).unwrap();
        assert_eq!(fs::read(dir.join("jobs.json")).unwrap(), b"[]");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
