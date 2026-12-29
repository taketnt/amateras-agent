//! Exclusive checkout and bounded parking of profile-scoped memory managers.
use crate::persistence::authority::vocabulary::RETRY_HORIZON_S;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant, SystemTime},
};

pub trait SessionManager: Send + 'static {
    fn owner_home(&self) -> &Path;
    fn session_id(&self) -> &str;
    fn flush_pending(&mut self, timeout: Duration);
    fn shutdown_all(self, owner: &Path);
}
struct Entry<M> {
    home: PathBuf,
    id: String,
    manager: M,
    idle: Instant,
    wall: SystemTime,
}
struct State<M> {
    closed: bool,
    entries: VecDeque<Entry<M>>,
    pending: usize,
}
pub struct ApiServerMemorySessions<M: SessionManager> {
    state: Arc<(Mutex<State<M>>, Condvar)>,
    max_size: usize,
    idle_ttl: Duration,
}
fn shutdown<M: SessionManager>(entry: Entry<M>) {
    let Entry {
        home, mut manager, ..
    } = entry;
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        manager.flush_pending(Duration::from_secs(10))
    }));
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| manager.shutdown_all(&home)));
}
impl<M: SessionManager> ApiServerMemorySessions<M> {
    pub fn new(max_size: usize, idle_ttl: Duration) -> Self {
        Self {
            state: Arc::new((
                Mutex::new(State {
                    closed: false,
                    entries: VecDeque::new(),
                    pending: 0,
                }),
                Condvar::new(),
            )),
            max_size,
            idle_ttl,
        }
    }
    fn evict(&self, entry: Entry<M>) {
        let state = self.state.clone();
        let slot = Arc::new(Mutex::new(Some(entry)));
        let backup = slot.clone();
        let finish = move || {
            if let Some(e) = slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
                shutdown(e)
            }
            state.0.lock().unwrap_or_else(|e| e.into_inner()).pending -= 1;
            state.1.notify_all();
        };
        if std::thread::Builder::new()
            .name("api-server-memory-evict".into())
            .spawn(finish)
            .is_err()
        {
            if let Some(e) = backup.lock().unwrap_or_else(|e| e.into_inner()).take() {
                shutdown(e)
            }
            self.state
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pending -= 1;
            self.state.1.notify_all();
        }
    }
    pub fn checkout(&self, home: &Path, session_id: &str) -> Option<M> {
        if session_id.is_empty() || !home.is_absolute() {
            return None;
        }
        let key = home.canonicalize().ok()?;
        let mut state = self.state.0.lock().ok()?;
        if state.closed {
            return None;
        }
        let index = state
            .entries
            .iter()
            .position(|e| e.home == key && e.id == session_id)?;
        let entry = state.entries.remove(index)?;
        if entry
            .wall
            .elapsed()
            .is_ok_and(|age| age <= Duration::from_secs(RETRY_HORIZON_S))
            && entry.manager.session_id() == session_id
            && entry
                .manager
                .owner_home()
                .canonicalize()
                .is_ok_and(|p| p == key)
        {
            return Some(entry.manager);
        }
        state.pending += 1;
        drop(state);
        self.evict(entry);
        None
    }
    pub fn checkin(&self, manager: M) -> Result<(), M> {
        if !manager.owner_home().is_absolute() || manager.session_id().trim().is_empty() {
            return Err(manager);
        }
        let Ok(home) = manager.owner_home().canonicalize() else {
            return Err(manager);
        };
        let id = manager.session_id().to_owned();
        let mut state = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        let entry = Entry {
            home,
            id,
            manager,
            idle: Instant::now(),
            wall: SystemTime::now(),
        };
        let mut stale = vec![];
        if state.closed || self.max_size == 0 {
            drop(state);
            shutdown(entry);
            return Ok(());
        }
        if let Some(i) = state
            .entries
            .iter()
            .position(|e| e.home == entry.home && e.id == entry.id)
        {
            if let Some(old) = state.entries.remove(i) {
                stale.push(old)
            }
        }
        while state.entries.len() >= self.max_size
            || state
                .entries
                .front()
                .is_some_and(|e| e.idle.elapsed() > self.idle_ttl)
        {
            if let Some(old) = state.entries.pop_front() {
                stale.push(old)
            } else {
                break;
            }
        }
        state.entries.push_back(entry);
        state.pending += stale.len();
        drop(state);
        for old in stale {
            self.evict(old)
        }
        Ok(())
    }
    pub fn close_all(&self, timeout: Duration) -> bool {
        let mut state = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        let entries = std::mem::take(&mut state.entries);
        state.pending += entries.len();
        drop(state);
        for e in entries {
            self.evict(e)
        }
        let state = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        let (state, _) = self
            .state
            .1
            .wait_timeout_while(state, timeout, |s| s.pending != 0)
            .unwrap_or_else(|e| e.into_inner());
        state.pending == 0
    }
    pub fn parked(&self) -> Vec<(PathBuf, String)> {
        self.state
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .iter()
            .map(|e| (e.home.clone(), e.id.clone()))
            .collect()
    }
}
