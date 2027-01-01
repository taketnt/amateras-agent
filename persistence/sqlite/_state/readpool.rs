//! Shared read-only connections, per-database quotas and process-wide FD budget.
use super::common::{canonical, stat_db_file_identity};
use rusqlite::{Connection, Error, OpenFlags, Result};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Condvar, LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};

pub const READ_POOL_MAX: usize = 8;
pub const READ_POOL_WAIT: Duration = Duration::from_millis(500);
pub const LONG_READS_PER_PATH: usize = 4;
pub const FD_HEADROOM_RESERVE: usize = 64;
const LONG_READ_FDS: usize = 2;
static STATE: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);
static AVAILABLE: Condvar = Condvar::new();
#[derive(Default)]
struct Registry {
    generation: u64,
    held: usize,
    opening: usize,
    budgets: HashMap<PathBuf, Budget>,
}
struct Idle {
    db: Connection,
    identity: Option<(u64, u64)>,
}
#[derive(Default)]
struct Budget {
    handles: usize,
    idle: Vec<Idle>,
    searches: usize,
    last_read: Option<Instant>,
    stats: Stats,
    last_warn: Option<Instant>,
    suppressed: u64,
}
#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub reads: u64,
    pub peak_in_use: usize,
    pub in_use: usize,
    pub waits: u64,
    pub wait_s_total: f64,
    pub wait_s_max: f64,
    pub waits_unserved: u64,
    pub writer_reads: u64,
    pub cap: usize,
    pub long_reads: usize,
}
fn registry() -> MutexGuard<'static, Registry> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}
fn notify(r: &mut Registry) {
    r.generation = r.generation.wrapping_add(1);
    AVAILABLE.notify_all();
}
pub fn slot_generation() -> u64 {
    registry().generation
}
pub fn notify_slot_returned() {
    notify(&mut registry());
}
pub fn wait_for_slot_since(seen: u64, timeout: Duration) -> bool {
    let start = Instant::now();
    let mut r = registry();
    while seen == r.generation {
        let left = timeout.saturating_sub(start.elapsed());
        if left.is_zero() {
            return false;
        }
        r = AVAILABLE
            .wait_timeout(r, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    true
}
pub fn proc_fd_targets(pid: u32) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
    Ok(fs::read_dir(format!("/proc/{pid}/fd"))?
        .flatten()
        .filter_map(|f| {
            let path = f.path();
            fs::read_link(&path).ok().map(|target| (target, path))
        })
        .collect())
}
fn fd_soft_limit() -> Option<usize> {
    fs::read_to_string("/proc/self/limits")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("Max open files")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
}
fn open_fd_count() -> Option<usize> {
    for name in ["/proc/self/fd", "/dev/fd"] {
        match fs::read_dir(name) {
            Ok(entries) => return Some(entries.count()),
            Err(e) if matches!(e.raw_os_error(), Some(23 | 24)) => return Some(usize::MAX),
            _ => {}
        }
    }
    None
}
pub fn process_read_ceiling() -> usize {
    fd_soft_limit()
        .map(|n| (n / 16).clamp(24, 256))
        .unwrap_or(256)
}
pub fn fd_headroom_ok(need: usize) -> bool {
    let Some(soft) = fd_soft_limit() else {
        return true;
    };
    open_fd_count()
        .map(|n| soft.saturating_sub(n).saturating_sub(need) >= FD_HEADROOM_RESERVE)
        .unwrap_or(true)
}
fn reclaim(r: &mut Registry) -> bool {
    let key = r
        .budgets
        .iter()
        .filter(|(_, b)| !b.idle.is_empty())
        .min_by_key(|(_, b)| b.last_read)
        .map(|(p, _)| p.clone());
    if let Some(key) = key {
        if let Some(b) = r.budgets.get_mut(&key) {
            b.idle.pop();
        }
        r.held -= 1;
        notify(r);
        true
    } else {
        false
    }
}
pub fn read_pool_stats() -> HashMap<PathBuf, Stats> {
    registry()
        .budgets
        .iter()
        .map(|(p, b)| (p.clone(), b.stats.clone()))
        .collect()
}
pub fn note_read_pool_exhausted(path: &Path) {
    let path = canonical(path);
    let mut r = registry();
    let Some(b) = r.budgets.get_mut(&path) else {
        return;
    };
    if b.last_warn
        .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
    {
        b.suppressed += 1;
        return;
    }
    let skipped = std::mem::take(&mut b.suppressed);
    b.last_warn = Some(Instant::now());
    drop(r);
    eprintln!(
        "SQLite read pool exhausted for {:?} ({} suppressed warnings)",
        path.file_name(),
        skipped
    );
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReadKind {
    Normal,
    Search,
    Long,
}
pub struct ReadPool {
    path: PathBuf,
}
impl ReadPool {
    pub fn new(path: &Path) -> Self {
        let path = canonical(path);
        let mut r = registry();
        let b = r.budgets.entry(path.clone()).or_default();
        b.handles += 1;
        b.stats.cap = READ_POOL_MAX;
        Self { path }
    }
    pub fn stats(&self) -> Stats {
        registry().budgets[&self.path].stats.clone()
    }
    pub fn note_writer_read(&self) {
        if let Some(b) = registry().budgets.get_mut(&self.path) {
            b.stats.writer_reads += 1;
        }
    }
    pub fn reclaim_idle(&self) -> bool {
        let mut r = registry();
        let removed = r.budgets.get_mut(&self.path).and_then(|b| b.idle.pop());
        if removed.is_some() {
            r.held -= 1;
            notify(&mut r);
        }
        removed.is_some()
    }
    fn reserve(&self, kind: ReadKind) -> Option<Lease<'_>> {
        let mut r = registry();
        let b = r.budgets.get_mut(&self.path)?;
        let long = kind == ReadKind::Long;
        if long {
            if b.stats.long_reads >= LONG_READS_PER_PATH {
                return None;
            }
        } else if b.stats.in_use >= READ_POOL_MAX
            || (kind == ReadKind::Search && b.searches >= READ_POOL_MAX / 2)
        {
            return None;
        }
        let cached = if long { None } else { b.idle.pop() };
        let opening = cached.is_none();
        if opening {
            let need = LONG_READ_FDS.saturating_mul(r.opening + 1);
            let ceiling = process_read_ceiling();
            let exhausted = |r: &Registry| (!long && r.held >= ceiling) || !fd_headroom_ok(need);
            if exhausted(&r) && (!reclaim(&mut r) || exhausted(&r)) {
                return None;
            }
            if !long {
                r.held += 1;
            }
            r.opening += 1;
        }
        let b = r.budgets.get_mut(&self.path)?;
        b.last_read = Some(Instant::now());
        if long {
            b.stats.long_reads += 1;
        } else {
            if kind == ReadKind::Search {
                b.searches += 1;
            }
            b.stats.reads += 1;
            b.stats.in_use += 1;
            b.stats.peak_in_use = b.stats.peak_in_use.max(b.stats.in_use);
        }
        Some(Lease {
            pool: self,
            kind,
            opening,
            conn: cached,
            returnable: false,
        })
    }
    fn note_wait(&self, elapsed: Duration, served: bool) {
        if let Some(b) = registry().budgets.get_mut(&self.path) {
            let s = &mut b.stats;
            s.waits += 1;
            s.wait_s_total += elapsed.as_secs_f64();
            s.wait_s_max = s.wait_s_max.max(elapsed.as_secs_f64());
            if !served {
                s.waits_unserved += 1;
            }
        }
    }
    /// A caller may serve a timed-out request on its serialized writer.
    pub fn with_reader<T>(
        &self,
        kind: ReadKind,
        timeout: Duration,
        read: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        let start = Instant::now();
        let mut waited = false;
        let mut lease = loop {
            let seen = slot_generation();
            if let Some(lease) = self.reserve(kind) {
                break lease;
            }
            waited = true;
            if !wait_for_slot_since(seen, timeout.saturating_sub(start.elapsed())) {
                self.note_wait(start.elapsed(), false);
                note_read_pool_exhausted(&self.path);
                return Err(Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                    Some("read pool exhausted".into()),
                ));
            }
        };
        if waited {
            self.note_wait(start.elapsed(), true);
        }
        if lease
            .conn
            .as_ref()
            .is_some_and(|c| c.identity != stat_db_file_identity(&self.path))
        {
            return Err(Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
                Some("state.db was replaced underneath a pooled reader".into()),
            ));
        }
        if lease.conn.is_none() {
            let identity = stat_db_file_identity(&self.path);
            let db = Connection::open_with_flags(
                &self.path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            db.pragma_update(None, "query_only", true)?;
            if identity != stat_db_file_identity(&self.path) {
                return Err(Error::InvalidQuery);
            }
            lease.conn = Some(Idle { db, identity });
            if lease.opening {
                registry().opening -= 1;
                lease.opening = false;
            }
        }
        let db = &lease.conn.as_ref().ok_or(Error::InvalidQuery)?.db;
        db.busy_timeout(timeout.min(Duration::from_millis(i32::MAX as u64)))?;
        let result = read(db);
        lease.returnable = result.is_ok()
            && db.is_autocommit()
            && db
                .query_row("SELECT COUNT(*)=1 FROM pragma_database_list", [], |r| {
                    r.get::<_, bool>(0)
                })
                .unwrap_or(false);
        if let Err(e) = &result {
            super::health::note_storage_error(&self.path, e);
        }
        result
    }
}
struct Lease<'a> {
    pool: &'a ReadPool,
    kind: ReadKind,
    opening: bool,
    conn: Option<Idle>,
    returnable: bool,
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut r = registry();
        if self.opening {
            r.opening -= 1;
        }
        if let Some(b) = r.budgets.get_mut(&self.pool.path) {
            if self.kind == ReadKind::Long {
                b.stats.long_reads -= 1;
            } else {
                b.stats.in_use -= 1;
                if self.kind == ReadKind::Search {
                    b.searches -= 1;
                }
                if let Some(idle) = self.conn.take().filter(|_| self.returnable) {
                    b.idle.push(idle);
                } else {
                    r.held -= 1;
                }
            }
        }
        notify(&mut r);
    }
}
impl Drop for ReadPool {
    fn drop(&mut self) {
        let mut r = registry();
        if let Some(b) = r.budgets.get_mut(&self.path) {
            b.handles -= 1;
            if b.handles == 0 {
                if let Some(b) = r.budgets.remove(&self.path) {
                    r.held -= b.idle.len();
                }
                notify(&mut r);
            }
        }
    }
}

pub const READ_POOL_WAIT_S: f64 = 0.5;
pub const READ_POOL_PROCESS_CAP: usize = 256;
pub const HANDLES_PER_PATH_WARN: usize = 4;
pub const FD_USAGE_CACHE_SECONDS: f64 = 0.25;
pub const POOL_EXHAUSTION_WARN_INTERVAL_S: f64 = 60.0;

crate::native::inputs::required! {
    St {
        cap,
        peak_in_use,
        reads,
        wait_s_max,
        wait_s_total,
        waits,
        waits_unserved,
        writer_reads,
    }
}

crate::native::inputs::assign! {
    St {
        set_peak_in_use ["peak_in_use"],
        set_wait_s_max ["wait_s_max"],
    }
}
