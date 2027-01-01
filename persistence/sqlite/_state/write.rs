//! In-process writer admission with bounded waits and owner diagnostics.
use rusqlite::{Connection, Error, Result};
use std::{
    panic::Location,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct Site {
    pub caller: &'static Location<'static>,
    pub callback: Option<&'static str>,
}
#[track_caller]
pub fn write_site<F>(_: &F) -> Site {
    Site {
        caller: Location::caller(),
        callback: Some(std::any::type_name::<F>()),
    }
}
#[track_caller]
pub fn read_site() -> Site {
    Site {
        caller: Location::caller(),
        callback: None,
    }
}
pub fn describe_site(site: Option<&Site>) -> String {
    let Some(site) = site else { return "?".into() };
    let mut result = site.caller.to_string();
    if let Some(cb) = site.callback {
        result.push_str(" -> ");
        result.push_str(cb);
    }
    result
}
#[derive(Clone, Debug)]
pub struct Owner {
    pub thread: String,
    pub site: Site,
    pub since: Instant,
}
#[derive(Default)]
struct State {
    owner: Option<Owner>,
    last_warning: Option<Instant>,
}
pub struct WriterMutex {
    path: PathBuf,
    state: Mutex<State>,
    released: Condvar,
}
#[must_use]
pub struct WriterGuard<'a> {
    lock: &'a WriterMutex,
}
impl Drop for WriterGuard<'_> {
    fn drop(&mut self) {
        let mut s = self.lock.state.lock().unwrap_or_else(|e| e.into_inner());
        s.owner = None;
        self.lock.released.notify_one();
    }
}
impl WriterMutex {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            state: Mutex::default(),
            released: Condvar::new(),
        }
    }
    pub fn owner(&self) -> Option<Owner> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .owner
            .clone()
    }
    /// Delay the first callback until both the mutex and SQL transaction are held.
    #[track_caller]
    pub fn execute_write<T>(
        &self,
        db: &mut Connection,
        deadline: Instant,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let _guard = writer_mutex_until(self, deadline, write_site(&f))?;
        if super::health::storage_state(&self.path) == super::health::STORAGE_CORRUPT {
            return Err(Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                Some("Database corruption detected. Writes refused.".into()),
            ));
        }
        let result = (|| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let value = f(&tx)?;
            tx.commit()?;
            Ok(value)
        })();
        if let Err(e) = &result {
            super::health::note_storage_error(&self.path, e);
        }
        result
    }
}
pub fn writer_mutex_until(
    lock: &WriterMutex,
    deadline: Instant,
    site: Site,
) -> Result<WriterGuard<'_>> {
    let patience = deadline.saturating_duration_since(Instant::now());
    let mut until = deadline;
    let mut extra = false;
    let mut s = lock.state.lock().unwrap_or_else(|e| e.into_inner());
    while s.owner.is_some() {
        let now = Instant::now();
        if now >= until {
            let late = now.saturating_duration_since(until);
            if !extra && late >= Duration::from_secs(1) && !patience.is_zero() {
                extra = true;
                until = now + late.min(patience);
                continue;
            }
            if s.last_warning
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
            {
                s.last_warning = Some(now);
                let owner = s.owner.clone();
                drop(s);
                if let Some(o) = owner {
                    eprintln!(
                        "SQLite writer timeout for {:?} in {}. Held by {} in {} for {:.1}s",
                        lock.path.file_name(),
                        describe_site(Some(&site)),
                        o.thread,
                        describe_site(Some(&o.site)),
                        o.since.elapsed().as_secs_f64()
                    );
                }
            }
            return Err(Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                Some("database is locked (in-process writer mutex exceeded write patience)".into()),
            ));
        }
        s = lock
            .released
            .wait_timeout(s, until - now)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    s.owner = Some(Owner {
        thread: thread::current().name().unwrap_or("unnamed").to_owned(),
        site,
        since: Instant::now(),
    });
    Ok(WriterGuard { lock })
}
/// Maintenance failures do not change the outcome of an already committed write.
pub fn maintain_after_commit(
    count: &mut u64,
    checkpoint_every: u64,
    merge_every: u64,
    checkpoint: impl FnOnce(),
    merge: impl FnOnce(),
) {
    *count = count.wrapping_add(1);
    if checkpoint_every != 0 && *count % checkpoint_every == 0 {
        checkpoint();
    }
    if merge_every != 0 && *count % merge_every == 0 {
        merge();
    }
}

pub fn matches_wrapper_names(value: &str) -> bool {
    matches!(value, "_write_sql" | "_write_rowcount")
}

pub const OWNER_LOG_INTERVAL_S: f64 = 30.0;
pub const STALL_S: f64 = 1.0;
