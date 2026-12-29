//! Shared holders are generation-specific. Each path has a separate lifecycle
//! lock so opening one profile cannot block another profile's I/O.
use super::{
    _holder::{HolderResult, StoreHolder},
    _state::{
        common::{canonical, stat_db_file_identity},
        dbfile::refuse_planted_state_db_link,
        lockguard::Identity,
    },
    conversation::sessions::APP_ID,
};
use crate::persistence::core::{errors::PersistenceError as Error, io_guard::check_storage_io};
use std::{
    collections::HashMap,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, MutexGuard, Weak},
};

#[derive(Default)]
struct Generations {
    live: Option<Arc<StoreHolder>>,
    leases: usize,
    retired: Vec<Weak<StoreHolder>>,
}
type Slot = Mutex<Generations>;
static SLOTS: LazyLock<Mutex<HashMap<PathBuf, Weak<Slot>>>> = LazyLock::new(Default::default);
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn slot_for(path: &Path) -> Arc<Slot> {
    let mut paths = lock(&SLOTS);
    paths.retain(|_, weak| weak.strong_count() != 0);
    if let Some(slot) = paths.get(path).and_then(Weak::upgrade) {
        return slot;
    }
    let slot = Arc::new(Mutex::default());
    paths.insert(path.into(), Arc::downgrade(&slot));
    slot
}
fn snapshot() -> Vec<(PathBuf, Arc<Slot>)> {
    lock(&SLOTS)
        .iter()
        .filter_map(|(path, weak)| Some((path.clone(), weak.upgrade()?)))
        .collect()
}
fn retire_live(g: &mut Generations) -> bool {
    if let Some(db) = g.live.take() {
        g.leases = 0;
        db.retire();
        if Arc::strong_count(&db) > 1 {
            g.retired.push(Arc::downgrade(&db));
        }
        true
    } else {
        false
    }
}

/// Dropping the last lease retires this generation. Cloning a lease holds
/// the same generation even if the path is replaced in the meantime.
pub struct Lease {
    slot: Arc<Slot>,
    db: Arc<StoreHolder>,
}
impl Clone for Lease {
    fn clone(&self) -> Self {
        let mut g = lock(&self.slot);
        if g.live.as_ref().is_some_and(|v| Arc::ptr_eq(v, &self.db)) {
            g.leases += 1;
        }
        Self {
            slot: self.slot.clone(),
            db: self.db.clone(),
        }
    }
}
impl Deref for Lease {
    type Target = StoreHolder;
    fn deref(&self) -> &Self::Target {
        &self.db
    }
}
impl Lease {
    pub fn same_generation(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.db, &other.db)
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut g = lock(&self.slot);
        if g.live.as_ref().is_some_and(|d| Arc::ptr_eq(d, &self.db)) {
            g.leases -= 1;
            if g.leases == 0 {
                if let Some(db) = g.live.take() {
                    db.retire();
                }
            }
        }
    }
}
pub fn acquire(path: &Path) -> HolderResult<Lease> {
    acquire_for(path, None)
}
pub fn acquire_for(path: &Path, fts_repair_identity: Option<Identity>) -> HolderResult<Lease> {
    check_storage_io("acquire shared SQLite holder").map_err(Error::PermanentStoreError)?;
    refuse_planted_state_db_link(path).map_err(|e| Error::StoreUnavailable(e.to_string()))?;
    let path = canonical(path);
    let slot = slot_for(&path);
    let mut g = lock(&slot);
    g.retired.retain(|h| h.strong_count() != 0);
    let now = stat_db_file_identity(&path);
    if fts_repair_identity.is_some() && fts_repair_identity != now {
        return Err(Error::StoreReplaced(path.display().to_string()));
    }
    if g.live.as_ref().is_some_and(|d| d.identity() != now) {
        retire_live(&mut g);
    }
    let db = if let Some(ref existing) = g.live {
        existing.check_generation()?;
        existing.clone()
    } else {
        let db = Arc::new(if let Some(id) = fts_repair_identity {
            StoreHolder::open_fts_repair_writer(&path, id)?
        } else {
            StoreHolder::open(&path)?
        });
        if db.identity() != stat_db_file_identity(&path)
            || (fts_repair_identity.is_some() && db.identity() != fts_repair_identity)
        {
            db.retire();
            return Err(Error::StoreReplaced(path.display().to_string()));
        }
        g.live = Some(db.clone());
        db
    };
    g.leases += 1;
    drop(g);
    Ok(Lease { slot, db })
}
pub fn release(lease: Lease) {
    drop(lease)
}
pub fn close_all() -> usize {
    close_matching(None)
}
pub fn close_all_under(root: &Path) -> usize {
    close_matching(Some(&canonical(root)))
}
fn close_matching(root: Option<&Path>) -> usize {
    let mut n = 0;
    for (path, slot) in snapshot() {
        if root.is_some_and(|base| !path.starts_with(base)) {
            continue;
        }
        let mut g = lock(&slot);
        n += usize::from(retire_live(&mut g));
        g.retired.retain(|w| w.strong_count() != 0);
    }
    n
}
pub fn other_generations_for_path(path: &Path, exclude: Option<&StoreHolder>) -> Vec<String> {
    let slot = slot_for(&canonical(path));
    let g = lock(&slot);
    let mut out = vec![];
    if let Some(ref db) = g.live {
        if !exclude.is_some_and(|e| std::ptr::eq(e, db.as_ref())) {
            out.push(format!(
                "in-process live StoreHolder generation (refcount {})",
                g.leases
            ));
        }
    }
    out
}
pub fn wal_active(path: &Path) -> bool {
    wal_active_on(path, stat_db_file_identity(path), None)
}
pub fn wal_active_on(path: &Path, id: Option<Identity>, application_id: Option<i64>) -> bool {
    if id.is_none() || application_id.is_some_and(|v| v != APP_ID) {
        return false;
    }
    let slot = slot_for(&canonical(path));
    let g = lock(&slot);
    g.live
        .as_ref()
        .is_some_and(|d| d.identity() == id && d.wal_active())
}
pub fn live_shared_session_dbs() -> Vec<Lease> {
    let mut live = vec![];
    for (_, slot) in snapshot() {
        let db = {
            let mut g = lock(&slot);
            if g.live.is_some() {
                g.leases += 1;
            }
            g.live.clone()
        };
        if let Some(db) = db {
            live.push(Lease { slot, db });
        }
    }
    live
}
pub fn borrow_live_shared_session_dbs<T>(f: impl FnOnce(&[Lease]) -> T) -> T {
    f(&live_shared_session_dbs())
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub live_generations: usize,
    pub retired_generations: usize,
    pub total_refcounts: usize,
}
pub fn stats() -> Stats {
    let mut counts = Stats::default();
    for (_, slot) in snapshot() {
        let g = lock(&slot);
        if g.live.is_some() {
            counts.live_generations += 1;
            counts.total_refcounts += g.leases;
        }
        counts.retired_generations += g.retired.iter().filter(|h| h.strong_count() != 0).count();
    }
    counts
}
