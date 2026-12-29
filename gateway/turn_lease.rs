//! Per-session FIFO turn leases. Compression can alias a held lease to its new target.
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};
pub const DEFAULT_MAX_LEASES: usize = 512;
pub const DEFAULT_LEASE_WAIT: Duration = Duration::from_secs(5);
#[derive(Debug, Clone)]
pub struct TurnLeaseTimeoutError {
    pub session_id: String,
    pub owner_key: String,
    pub generation: u64,
    pub wait: Duration,
}
impl std::fmt::Display for TurnLeaseTimeoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Turn lease wait timed out after {:?} on {} for {} (generation {})",
            self.wait, self.session_id, self.owner_key, self.generation
        )
    }
}
impl std::error::Error for TurnLeaseTimeoutError {}
struct Slot {
    changed: Arc<Condvar>,
    holder: Option<u64>,
    waiters: VecDeque<u64>,
    last: Instant,
}
impl Slot {
    fn idle(&self) -> bool {
        self.holder.is_none() && self.waiters.is_empty()
    }
}
struct Shared {
    entries: Mutex<HashMap<String, Arc<Mutex<Slot>>>>,
    ticket: Mutex<u64>,
    max: usize,
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
#[derive(Clone)]
pub struct SessionTurnLeaseRegistry(Arc<Shared>);
pub struct TurnLeaseToken {
    registry: SessionTurnLeaseRegistry,
    slot: Arc<Mutex<Slot>>,
    ticket: u64,
    session_id: String,
    owner_key: String,
    generation: u64,
    released: bool,
}
impl Default for SessionTurnLeaseRegistry {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_LEASES)
    }
}
impl SessionTurnLeaseRegistry {
    pub fn new(max: usize) -> Self {
        Self(Arc::new(Shared {
            entries: Mutex::default(),
            ticket: Mutex::new(0),
            max: max.max(1),
        }))
    }
    /// Blocking acquisition runs on a worker. Never wait while holding the registry map.
    pub fn acquire(
        &self,
        sid: &str,
        owner_key: &str,
        generation: u64,
        timeout: Option<Duration>,
    ) -> Result<Option<TurnLeaseToken>, TurnLeaseTimeoutError> {
        if sid.is_empty() {
            return Ok(None);
        }
        let wait = timeout
            .filter(|d| !d.is_zero())
            .unwrap_or(DEFAULT_LEASE_WAIT);
        let timeout_error = || TurnLeaseTimeoutError {
            session_id: sid.into(),
            owner_key: owner_key.into(),
            generation,
            wait,
        };
        let started = Instant::now();
        let ticket = {
            let mut n = lock(&self.0.ticket);
            *n = n.checked_add(1).ok_or_else(timeout_error)?;
            *n
        };
        let slot = {
            let mut map = lock(&self.0.entries);
            if !map.contains_key(sid) && map.len() >= self.0.max {
                let mut idle: Vec<_> = map
                    .iter()
                    .filter_map(|(k, v)| {
                        let lease = lock(v);
                        lease.idle().then(|| (lease.last, k.clone()))
                    })
                    .collect();
                idle.sort_unstable();
                for (_, key) in idle.into_iter().take(map.len() - self.0.max + 1) {
                    map.remove(&key);
                }
            }
            let slot = map
                .entry(sid.into())
                .or_insert_with(|| {
                    Arc::new(Mutex::new(Slot {
                        changed: Arc::new(Condvar::new()),
                        holder: None,
                        waiters: VecDeque::new(),
                        last: Instant::now(),
                    }))
                })
                .clone();
            lock(&slot).waiters.push_back(ticket);
            slot
        };
        let mut state = lock(&slot);
        let changed = state.changed.clone();
        loop {
            if started.elapsed() >= wait {
                state.waiters.retain(|v| *v != ticket);
                drop(state);
                changed.notify_all();
                return Err(timeout_error());
            }
            if state.holder.is_none() && state.waiters.front() == Some(&ticket) {
                state.waiters.pop_front();
                state.holder = Some(ticket);
                state.last = Instant::now();
                break;
            }
            state = changed
                .wait_timeout(state, wait.saturating_sub(started.elapsed()))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        drop(state);
        Ok(Some(TurnLeaseToken {
            registry: self.clone(),
            slot,
            ticket,
            session_id: sid.into(),
            owner_key: owner_key.into(),
            generation,
            released: false,
        }))
    }
}
impl TurnLeaseToken {
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    pub fn owner_key(&self) -> &str {
        &self.owner_key
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn released(&self) -> bool {
        self.released
    }
    pub fn rebind(&mut self, target: &str) -> bool {
        if self.released || target.is_empty() || target == self.session_id {
            return false;
        }
        let mut map = lock(&self.registry.0.entries);
        let mut state = lock(&self.slot);
        if state.holder != Some(self.ticket) {
            return false;
        }
        if map
            .get(target)
            .is_some_and(|slot| !Arc::ptr_eq(slot, &self.slot) && !lock(slot).idle())
        {
            return false;
        }
        map.insert(target.into(), self.slot.clone());
        self.session_id = target.into();
        state.last = Instant::now();
        true
    }
    pub fn release(&mut self) -> bool {
        if self.released {
            return false;
        }
        self.released = true;
        let mut state = lock(&self.slot);
        if state.holder != Some(self.ticket) {
            return false;
        }
        state.holder = None;
        state.last = Instant::now();
        state.changed.notify_all();
        true
    }
}
impl Drop for TurnLeaseToken {
    fn drop(&mut self) {
        self.release();
    }
}
