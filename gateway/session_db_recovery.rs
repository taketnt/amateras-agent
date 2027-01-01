//! Per-home recovery with a single opener, bounded exponential backoff and stale-open rejection.
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub const INITIAL_RETRY_DELAY_SECONDS: u64 = 1;
pub const MAX_RETRY_DELAY_SECONDS: u64 = 60;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Health {
    Ok,
    Unavailable,
    Retrying,
}
#[derive(Default)]
struct Failure {
    count: u32,
    retry: Option<Instant>,
    opening: Option<u64>,
    error: String,
}
struct State<T> {
    handles: BTreeMap<PathBuf, Arc<T>>,
    failures: BTreeMap<PathBuf, Failure>,
    generation: u64,
}
pub struct RecoverableHandleCache<T> {
    state: Mutex<State<T>>,
    initial: Duration,
    maximum: Duration,
}
impl<T> Default for RecoverableHandleCache<T> {
    fn default() -> Self {
        Self::new(
            Duration::from_secs(INITIAL_RETRY_DELAY_SECONDS),
            Duration::from_secs(MAX_RETRY_DELAY_SECONDS),
        )
    }
}
impl<T> RecoverableHandleCache<T> {
    pub fn new(initial: Duration, maximum: Duration) -> Self {
        Self {
            initial,
            maximum: maximum.max(initial),
            state: Mutex::new(State {
                handles: BTreeMap::new(),
                failures: BTreeMap::new(),
                generation: 0,
            }),
        }
    }
    pub fn get(
        &self,
        path: &Path,
        open: impl FnOnce(&Path) -> Result<T, String>,
    ) -> Result<Option<Arc<T>>, String> {
        self.get_with(path, open, |_| true, |_| true, || {})
    }
    pub fn get_with(
        &self,
        path: &Path,
        open: impl FnOnce(&Path) -> Result<T, String>,
        valid: impl Fn(&T) -> bool,
        retryable: impl Fn(&str) -> bool,
        on_recovered: impl FnOnce(),
    ) -> Result<Option<Arc<T>>, String> {
        let token = {
            let mut s = self.state.lock().map_err(|_| "session cache unavailable")?;
            if let Some(existing) = s.handles.get(path) {
                if valid(existing.as_ref()) {
                    return Ok(Some(existing.clone()));
                }
                s.handles.remove(path);
            }
            if s.failures
                .get(path)
                .is_some_and(|v| v.opening.is_some() || v.retry.is_some_and(|t| t > Instant::now()))
            {
                return Ok(None);
            }
            s.generation = s
                .generation
                .checked_add(1)
                .ok_or("session generation exhausted")?;
            let token = s.generation;
            s.failures.entry(path.into()).or_default().opening = Some(token);
            token
        };
        let opened = open(path);
        let mut state = self.state.lock().map_err(|_| "session cache unavailable")?;
        if state.failures.get(path).and_then(|v| v.opening) != Some(token) {
            drop(state);
            drop(opened);
            return Ok(None);
        }
        match opened {
            Ok(handle) => {
                let recovered = state.failures.remove(path).is_some_and(|v| v.count > 0);
                let handle = Arc::new(handle);
                state.handles.insert(path.to_path_buf(), handle.clone());
                drop(state);
                if recovered {
                    on_recovered()
                }
                Ok(Some(handle))
            }
            Err(error) => {
                if !retryable(&error) {
                    state.failures.remove(path);
                    return Err(error);
                }
                let slot = state.failures.entry(path.into()).or_default();
                let delay = self
                    .initial
                    .saturating_mul(1u32 << slot.count.min(30))
                    .min(self.maximum);
                slot.retry = Instant::now().checked_add(delay);
                slot.count = slot.count.saturating_add(1);
                slot.opening = None;
                slot.error = error.clone();
                Err(error)
            }
        }
    }
    pub fn last_error(&self, path: &Path) -> Option<String> {
        self.state
            .lock()
            .ok()?
            .failures
            .get(path)
            .map(|v| v.error.clone())
            .filter(|s| !s.is_empty())
    }
    pub fn health(&self) -> Health {
        let Ok(state) = self.state.lock() else {
            return Health::Unavailable;
        };
        state
            .failures
            .values()
            .filter(|f| f.count > 0)
            .map(|f| {
                if f.opening.is_some() {
                    Health::Retrying
                } else {
                    Health::Unavailable
                }
            })
            .max()
            .unwrap_or(Health::Ok)
    }
    /// Existing borrowers finish using their Arc. Openers still in flight cannot repopulate a retired home.
    pub fn forget(&self, path: &Path) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.failures.remove(path);
        let handle = state.handles.remove(path);
        drop(state);
        drop(handle);
    }
    pub fn close_all(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.failures.clear();
        let handles = std::mem::take(&mut state.handles);
        drop(state);
        drop(handles);
    }
}
pub type SessionDbCache = RecoverableHandleCache<Mutex<Connection>>;
impl RecoverableHandleCache<Mutex<Connection>> {
    /// Open only an existing, trusted profile database. Never silently switch to empty storage.
    pub fn open_existing(&self, db_path: &Path) -> Result<Option<Arc<Mutex<Connection>>>, String> {
        if !db_path.is_absolute() {
            return Err("absolute session database path required".into());
        }
        self.get(db_path, |path| {
            let db = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )
            .map_err(|e| e.to_string())?;
            db.busy_timeout(Duration::from_secs(2))
                .map_err(|e| e.to_string())?;
            db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;")
                .map_err(|e| e.to_string())?;
            db.prepare("SELECT id FROM sessions LIMIT 0")
                .map_err(|e| e.to_string())?;
            Ok(Mutex::new(db))
        })
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Unavailable {
        failures: i64 => 0,
        next_retry_at: f64 => 0.0,
        in_flight: bool => false,
        error: String => "",
    }
}
