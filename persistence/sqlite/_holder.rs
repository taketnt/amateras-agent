//! Owned connection, bounded read and write admission, and generation fences.
use super::{
    _backend::translate,
    _schema as schema,
    _state::{
        common::{canonical, stat_db_file_identity},
        dbfile::{self, stat_sqlite_sidecar_identity},
        errors::{classify_message, classify_persistence_error, STATE_DB_GENERATION_KEY},
        guard, health,
        lockguard::Identity,
        readpool::{ReadKind, ReadPool, READ_POOL_WAIT},
        write::{read_site, write_site, writer_mutex_until, WriterMutex},
    },
    conversation::{
        _store::usage,
        sessions::{connect, APP_ID},
    },
    housekeeping::state_meta,
};
use crate::persistence::{
    conversation::usage::UsageDelta,
    core::{errors::PersistenceError as Error, io_guard::check_storage_io},
};
use rusqlite::{config::DbConfig, Connection, OpenFlags, Transaction, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};
pub type HolderResult<T> = Result<T, Error>;
pub const WRITE_PATIENCE: Duration = Duration::from_secs(20);
pub const TRANSCRIPT_WRITE_PATIENCE: Duration = Duration::from_secs(60);
pub const ACTIVITY_WRITE_PATIENCE: Duration = Duration::from_millis(500);
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn unavailable(reason: impl Into<String>) -> Error {
    Error::StoreUnavailable(reason.into())
}
fn configure(db: &Connection, read_only: bool) -> rusqlite::Result<()> {
    if !db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)? {
        return Err(rusqlite::Error::InvalidQuery);
    }
    db.busy_timeout(Duration::from_secs(1))?;
    db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA foreign_keys=ON;")?;
    if read_only {
        db.execute_batch("PRAGMA query_only=ON;")?
    } else {
        db.execute_batch("PRAGMA synchronous=FULL;")?
    }
    Ok(())
}
fn open_existing(path: &Path, read_only: bool) -> rusqlite::Result<Connection> {
    let access = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let db = Connection::open_with_flags(
        path,
        access | OpenFlags::SQLITE_OPEN_NOFOLLOW | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    configure(&db, read_only)?;
    Ok(db)
}
fn sql_error(path: &Path, e: rusqlite::Error) -> Error {
    if health::note_storage_error(path, &e) {
        return Error::CorruptStoreError(e.to_string());
    }
    if classify_persistence_error(&e) == "fts_index" {
        return Error::SearchIndexCorrupt(e.to_string());
    }
    if super::_state::errors::is_malformed_schema_error(&e) {
        return Error::MalformedSchema(e.to_string());
    }
    translate(e)
}
struct Handles {
    writer: Option<Connection>,
    pool: Option<Arc<ReadPool>>,
}
pub struct StoreHolder {
    path: PathBuf,
    read_only: bool,
    identity: Option<Identity>,
    generation: Option<String>,
    sidecars: Mutex<BTreeMap<String, Identity>>,
    wal: bool,
    handles: Mutex<Handles>,
    mutex: WriterMutex,
    writes: AtomicU64,
    retired: AtomicBool,
    halted: AtomicU8,
}
impl StoreHolder {
    pub fn open(path: &Path) -> HolderResult<Self> {
        Self::new(path, false)
    }
    pub fn open_read_only(path: &Path) -> HolderResult<Self> {
        Self::new(path, true)
    }
    pub fn new(path: &Path, read_only: bool) -> HolderResult<Self> {
        let result = Self::initialize(path, read_only, None);
        guard::set_last_init_error(result.as_ref().err().map(ToString::to_string));
        result
    }
    pub fn open_fts_repair_writer(path: &Path, identity: Identity) -> HolderResult<Self> {
        Self::initialize(path, false, Some(identity))
    }
    fn initialize(path: &Path, read_only: bool, repair: Option<Identity>) -> HolderResult<Self> {
        check_storage_io("open SQLite holder").map_err(Error::PermanentStoreError)?;
        guard::check_test_isolation(path).map_err(|e| unavailable(e.to_string()))?;
        dbfile::refuse_planted_state_db_link(path).map_err(|e| unavailable(e.to_string()))?;
        let path = canonical(path);
        if health::storage_state(&path) == health::STORAGE_CORRUPT {
            return Err(Error::StoreQuarantined(path.display().to_string()));
        }
        dbfile::refuse_deleted_wal_generation(&path)
            .map_err(|e| Error::DeletedWalGeneration(e.to_string()))?;
        let before = stat_db_file_identity(&path);
        let err = |e| sql_error(&path, e);
        if repair.is_some() && before != repair {
            return Err(Error::StoreReplaced(path.display().to_string()));
        }
        let db = if read_only || repair.is_some() {
            open_existing(&path, read_only).map_err(err)?
        } else {
            let db = connect(&path, true).map_err(|msg| {
                if classify_message(&msg) == "corrupt"
                    && !msg.to_lowercase().contains("malformed database schema")
                {
                    health::mark_storage_corrupt(&path, &msg);
                    Error::CorruptStoreError(msg)
                } else if classify_message(&msg) == "locked" {
                    Error::contention(msg)
                } else {
                    Error::PermanentStoreError(msg)
                }
            })?;
            configure(&db, false).map_err(err)?;
            db
        };
        let identity = stat_db_file_identity(&path);
        if before.is_some() && before != identity {
            return Err(Error::StoreReplaced(path.display().to_string()));
        }
        if let Some(detail) = schema::declared_schema_drift(&db).map_err(err)? {
            return Err(Error::MalformedSchema(detail));
        }
        if !read_only && repair.is_none() {
            match db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0)) {
                Ok(_) => {}
                Err(e) if matches!(classify_persistence_error(&e), "locked" | "unknown") => {}
                Err(e) => return Err(err(e)),
            }
        }
        let wal = db
            .query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
            .map_err(err)?
            .eq_ignore_ascii_case("wal");
        let generation = if read_only || repair.is_some() {
            schema::generation(&db).map_err(err)?
        } else {
            Some(schema::ensure_db_file_generation(&db).map_err(err)?)
        };
        if stat_db_file_identity(&path) != identity {
            return Err(Error::StoreReplaced(path.display().to_string()));
        }
        let result = Self {
            read_only,
            identity,
            generation,
            wal,
            sidecars: Mutex::new(if wal {
                stat_sqlite_sidecar_identity(&path)
            } else {
                BTreeMap::new()
            }),
            mutex: WriterMutex::new(&path),
            handles: Mutex::new(Handles {
                writer: Some(db),
                pool: Some(Arc::new(ReadPool::new(&path))),
            }),
            path,
            writes: AtomicU64::new(0),
            retired: AtomicBool::new(false),
            halted: AtomicU8::new(0),
        };
        result.check_generation()?;
        Ok(result)
    }
    pub fn db_path(&self) -> &Path {
        &self.path
    }
    pub fn identity(&self) -> Option<Identity> {
        self.identity
    }
    pub fn read_only(&self) -> bool {
        self.read_only
    }
    pub fn wal_active(&self) -> bool {
        self.wal
            && !self.retired.load(Ordering::Acquire)
            && self.halted.load(Ordering::Acquire) == 0
    }
    pub fn is_closed(&self) -> bool {
        lock(&self.handles).writer.is_none()
    }
    fn fault(&self, kind: u8) -> Error {
        let _ = self
            .halted
            .compare_exchange(0, kind, Ordering::AcqRel, Ordering::Acquire);
        let msg = self.path.display().to_string();
        match self.halted.load(Ordering::Acquire) {
            1 => Error::StoreReplaced(msg),
            2 => Error::DeletedWalGeneration(msg),
            _ => Error::StoreQuarantined(msg),
        }
    }
    pub fn check_generation(&self) -> HolderResult<()> {
        if self.retired.load(Ordering::Acquire) {
            return Err(unavailable("Retired SQLite holder"));
        }
        let fault = self.halted.load(Ordering::Acquire);
        if fault != 0 {
            return Err(self.fault(fault));
        }
        if health::storage_state(&self.path) == health::STORAGE_CORRUPT {
            return Err(self.fault(3));
        }
        if !self.path.is_file() || stat_db_file_identity(&self.path) != self.identity {
            return Err(self.fault(1));
        }
        if self.wal {
            let current = stat_sqlite_sidecar_identity(&self.path);
            let mut known = lock(&self.sidecars);
            if known.iter().any(|(name, id)| current.get(name) != Some(id)) {
                let first = self
                    .halted
                    .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok();
                if first {
                    let _ = dbfile::capture_retired_wal_generation(&self.path, &known, "halt");
                }
                return Err(self.fault(2));
            }
            known.extend(current);
        }
        Ok(())
    }
    fn verify(&self, db: &Connection) -> HolderResult<()> {
        self.check_generation()?;
        let app: i64 = db
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .map_err(|e| sql_error(&self.path, e))?;
        if app != APP_ID
            || schema::generation(db).map_err(|e| sql_error(&self.path, e))? != self.generation
        {
            return Err(self.fault(1));
        }
        Ok(())
    }
    fn reopen_locked(&self, h: &mut Handles) -> HolderResult<()> {
        self.check_generation()?;
        if h.writer.is_some() {
            return Ok(());
        }
        if self.read_only {
            return Err(unavailable("Closed read-only database"));
        }
        dbfile::refuse_deleted_wal_generation(&self.path).map_err(|_| self.fault(2))?;
        let db = open_existing(&self.path, false).map_err(|e| sql_error(&self.path, e))?;
        self.verify(&db)?;
        h.writer = Some(db);
        h.pool = Some(Arc::new(ReadPool::new(&self.path)));
        Ok(())
    }
    pub fn reopen(&self) -> HolderResult<()> {
        check_storage_io("reopen SQLite holder").map_err(Error::PermanentStoreError)?;
        let _owner = writer_mutex_until(&self.mutex, Instant::now() + WRITE_PATIENCE, read_site())
            .map_err(translate)?;
        self.reopen_locked(&mut lock(&self.handles))
    }
    /// Hold one snapshot for the entire callback. Only an unstarted callback
    /// can fall back to the writer when all read permits are occupied.
    #[track_caller]
    pub fn read<T>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> HolderResult<T> {
        self.read_with_timeout(ReadKind::Normal, READ_POOL_WAIT, f)
    }
    #[track_caller]
    pub fn read_with_timeout<T>(
        &self,
        kind: ReadKind,
        timeout: Duration,
        f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> HolderResult<T> {
        crate::amateras_state_loop_guard::check_current("read")
            .map_err(Error::PermanentStoreError)?;
        check_storage_io("read SQLite holder").map_err(Error::PermanentStoreError)?;
        self.check_generation()?;
        let pool = self.handles.try_lock().ok().and_then(|h| h.pool.clone());
        let mut pending = Some(f);
        if let Some(p) = &pool {
            let result = p.with_reader(kind, timeout, |db| {
                configure(db, true)?;
                db.busy_timeout(timeout.min(Duration::from_millis(i32::MAX as u64)))?;
                let tx = db.unchecked_transaction()?;
                if let Err(e) = self.verify(&tx) {
                    return Ok(Err(e));
                }
                let callback = pending.take().ok_or(rusqlite::Error::InvalidQuery)?;
                let value = callback(&tx)?;
                Ok(self.check_generation().map(|_| value))
            });
            match result {
                Ok(result) => return result,
                Err(e) if pending.is_some() && classify_persistence_error(&e) == "locked" => {
                    p.note_writer_read()
                }
                Err(e) => return Err(sql_error(&self.path, e)),
            }
        }
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| unavailable("Invalid read patience"))?;
        let _guard = writer_mutex_until(&self.mutex, deadline, read_site()).map_err(translate)?;
        let mut h = lock(&self.handles);
        self.reopen_locked(&mut h)?;
        let db = h
            .writer
            .as_ref()
            .ok_or_else(|| unavailable("Missing SQLite writer"))?;
        let tx = db
            .unchecked_transaction()
            .map_err(|e| sql_error(&self.path, e))?;
        self.verify(&tx)?;
        let f = pending
            .take()
            .ok_or_else(|| unavailable("Read already started"))?;
        let value = f(&tx).map_err(|e| sql_error(&self.path, e))?;
        self.check_generation()?;
        Ok(value)
    }
    #[track_caller]
    pub fn execute_write<T>(
        &self,
        patience: Duration,
        f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> HolderResult<T> {
        crate::amateras_state_loop_guard::check_current("write")
            .map_err(Error::PermanentStoreError)?;
        check_storage_io("write SQLite holder").map_err(Error::PermanentStoreError)?;
        if self.read_only {
            return Err(Error::PermanentStoreError("Read-only SQLite holder".into()));
        }
        self.check_generation()?;
        let deadline = Instant::now()
            .checked_add(patience)
            .ok_or_else(|| unavailable("Invalid write patience"))?;
        let _guard =
            writer_mutex_until(&self.mutex, deadline, write_site(&f)).map_err(translate)?;
        let mut h = lock(&self.handles);
        self.reopen_locked(&mut h)?;
        let db = h
            .writer
            .as_ref()
            .ok_or_else(|| unavailable("Missing SQLite writer"))?;
        let err = |e| sql_error(&self.path, e);
        db.busy_timeout(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(i32::MAX as u64)),
        )
        .map_err(err)?;
        let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(err)?;
        self.verify(&tx)?;
        let value = f(&tx).map_err(err)?;
        self.verify(&tx)?;
        tx.commit().map_err(err)?;
        let n = self.writes.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if self.check_generation().is_ok() {
            if n % 50 == 0 && self.wal {
                if let Err(e) = db.execute_batch("PRAGMA wal_checkpoint(PASSIVE)") {
                    health::note_storage_error(&self.path, &e);
                }
            }
            if n % 1000 == 0 && self.check_generation().is_ok() {
                if let Err(e) = schema::merge_fts_incrementally(db, 500, 4) {
                    health::note_storage_error(&self.path, &e);
                }
            }
        }
        Ok(value)
    }
    pub fn get_meta(&self, key: &str) -> HolderResult<Option<String>> {
        self.read(|tx| state_meta::get(tx, key))
    }
    pub fn get_meta_many(&self, keys: &[String]) -> HolderResult<Vec<Option<String>>> {
        self.read(|tx| keys.iter().map(|key| state_meta::get(tx, key)).collect())
    }
    pub fn list_meta_prefix(&self, prefix: &str) -> HolderResult<Vec<(String, String)>> {
        self.read(|tx| state_meta::list_prefix(tx, prefix))
    }
    pub fn set_meta(&self, key: &str, value: &str) -> HolderResult<()> {
        if key == STATE_DB_GENERATION_KEY {
            return Err(Error::PermanentStoreError("Reserved generation key".into()));
        }
        self.execute_write(WRITE_PATIENCE, |tx| state_meta::set(tx, key, value))
    }
    pub fn replace_meta(&self, key: &str, expected: &str, value: &str) -> HolderResult<bool> {
        if key == STATE_DB_GENERATION_KEY {
            return Err(Error::PermanentStoreError("Reserved generation key".into()));
        }
        self.execute_write(WRITE_PATIENCE, |tx| {
            Ok(tx.execute(
                "UPDATE state_meta SET value=? WHERE key=? AND value=?",
                [value, key, expected],
            )? == 1)
        })
    }
    pub fn store_system_prompt(&self, prompt: &str) -> HolderResult<String> {
        let hash = format!("{:x}", Sha256::digest(prompt.as_bytes()));
        self.execute_write(WRITE_PATIENCE, |tx| {
            tx.execute(
                "INSERT OR IGNORE INTO system_prompts(hash,prompt) VALUES(?,?)",
                [hash.as_str(), prompt],
            )?;
            Ok(hash)
        })
    }
    pub fn apply_token_batch(
        &self,
        batch: &[(String, UsageDelta, Option<String>, bool, bool)],
    ) -> HolderResult<()> {
        self.execute_write(WRITE_PATIENCE, |tx| {
            for (sid, delta, model, absolute, auxiliary) in batch {
                usage::update_token_counts(
                    tx,
                    sid,
                    delta,
                    model.as_deref(),
                    *absolute,
                    *auxiliary,
                )?;
            }
            Ok(())
        })
    }
    pub fn close(&self) -> HolderResult<()> {
        let _owner = writer_mutex_until(&self.mutex, Instant::now() + WRITE_PATIENCE, read_site())
            .map_err(translate)?;
        let mut h = lock(&self.handles);
        let fence = self.check_generation();
        h.pool.take();
        h.writer.take();
        if self.retired.load(Ordering::Acquire) {
            Ok(())
        } else {
            fence
        }
    }
    pub(crate) fn retire(&self) {
        let _ = self.check_generation();
        self.retired.store(true, Ordering::Release);
        if let Ok(mut h) = self.handles.try_lock() {
            h.pool.take();
            h.writer.take();
        }
    }
}

crate::native::inputs::fields! {
    Kwargs {
        absolute,
    }
}

pub const READ_OPEN_RETRY_SECONDS: f64 = 60.0;
pub const READ_BUSY_TIMEOUT_S: f64 = 5.0;
pub const CHECKPOINT_LOCK_TIMEOUT_S: f64 = 1.0;
pub const READ_WRITER_LOCK_TIMEOUT_S: f64 = 5.0;

crate::native::inputs::checks! {
    Kwargs {
        has_absolute ["absolute"] truthy,
    }
}
