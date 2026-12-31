//! Credit only wall intervals proven to belong to one live, fenced compression attempt.
use super::turn_setup_io::{GatewayPool, GatewayPools};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::{HashMap, VecDeque},
    sync::mpsc,
    time::{Duration, Instant},
};

pub const POLL_SECONDS: f64 = 0.25;
pub const DECISION_TIMEOUT_SECONDS: f64 = 1.;
pub const SPENT_LEDGER_MAX: usize = 512;
#[derive(Clone, Debug)]
pub struct CompressionLockRead {
    pub active: bool,
    pub holder: Option<String>,
}
pub fn read_sqlite_lock(
    db: &Connection,
    sid: &str,
    epoch: f64,
) -> rusqlite::Result<CompressionLockRead> {
    if !epoch.is_finite() || sid.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let row = db
        .query_row(
            "SELECT holder FROM compression_locks WHERE session_id=? AND expires_at>?",
            params![sid, epoch],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?;
    Ok(CompressionLockRead {
        active: row.is_some(),
        holder: row.flatten().filter(|s| !s.is_empty()),
    })
}
pub fn read_lock_bounded(
    pools: &GatewayPools,
    remaining: f64,
    probe: impl FnOnce() -> Option<CompressionLockRead> + Send + 'static,
) -> Option<CompressionLockRead> {
    if remaining <= 0. || remaining.is_nan() {
        return None;
    }
    let start = Instant::now();
    let limit = Duration::from_secs_f64(remaining.min(DECISION_TIMEOUT_SECONDS));
    let (tx, rx) = mpsc::sync_channel(1);
    let work = pools
        .run_pool_io(GatewayPool::CompressionDecision, move || {
            let _ = tx.send(probe());
        })
        .ok()?;
    match rx.recv_timeout(limit.saturating_sub(start.elapsed())) {
        Ok(answer) => answer,
        Err(_) => {
            work.cancel();
            None
        }
    }
}
pub fn confirmed_holder(
    pools: &GatewayPools,
    remaining: f64,
    holder: &str,
    fenced: impl Fn(&str) -> bool,
    read: impl FnOnce() -> Option<CompressionLockRead> + Send + 'static,
) -> bool {
    fenced(holder)
        && read_lock_bounded(pools, remaining, read)
            .is_some_and(|r| r.active && r.holder.as_deref() == Some(holder))
        && fenced(holder)
}
pub fn compression_active_for_decision(
    pools: &GatewayPools,
    read: impl FnOnce() -> Option<CompressionLockRead> + Send + 'static,
) -> Option<bool> {
    read_lock_bounded(pools, DECISION_TIMEOUT_SECONDS, read).map(|r| r.active)
}

pub struct DetachedHygiene {
    pub session_id: String,
    pub holder: String,
    pub route: [Option<String>; 3],
    pub reserve: usize,
    pub generation: u64,
}
impl DetachedHygiene {
    pub fn active(&self, done: bool, cancelled: bool, fenced: impl FnOnce(&str) -> bool) -> bool {
        !done && !cancelled && fenced(&self.holder)
    }
}
#[derive(Clone, Default)]
struct Observed {
    holder: String,
    seconds: f64,
    until: f64,
    pending_to: f64,
}
impl Observed {
    fn span(&mut self, start: f64, end: f64) {
        self.seconds += (end - start.max(self.until)).max(0.);
        self.until = self.until.max(end);
    }
}
#[derive(Default)]
pub struct Holds {
    detached: HashMap<String, DetachedHygiene>,
    spent: HashMap<String, Observed>,
    order: VecDeque<String>,
}
impl Holds {
    pub fn register_detached(&mut self, key: &str, job: DetachedHygiene) {
        self.detached.insert(key.into(), job);
    }
    pub fn detached_hygiene(&self, key: &str) -> Option<&DetachedHygiene> {
        self.detached.get(key)
    }
    pub fn forget_detached(&mut self, key: &str, generation: u64, holder: &str) {
        if self
            .detached
            .get(key)
            .is_some_and(|j| j.generation == generation && j.holder == holder)
        {
            self.detached.remove(key);
        }
    }
    fn put(&mut self, key: &str, entry: Observed) {
        self.order.retain(|k| k != key);
        self.order.push_back(key.into());
        self.spent.insert(key.into(), entry);
        while self.order.len() > SPENT_LEDGER_MAX {
            if let Some(old) = self.order.pop_front() {
                self.spent.remove(&old);
            }
        }
    }
    fn entry(&self, key: &str, holder: &str) -> Observed {
        self.spent
            .get(key)
            .filter(|v| v.holder == holder)
            .cloned()
            .unwrap_or_else(|| Observed {
                holder: holder.into(),
                ..Default::default()
            })
    }
    pub fn note_turn_hold_observed(
        &mut self,
        key: &str,
        holder: &str,
        start: f64,
        end: f64,
        fenced: impl FnOnce(&str) -> bool,
    ) {
        if key.is_empty()
            || holder.is_empty()
            || !start.is_finite()
            || !end.is_finite()
            || start >= end
            || !fenced(holder)
        {
            return;
        }
        let mut entry = self.entry(key, holder);
        entry.span(start, end);
        self.put(key, entry);
    }
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    Wait(f64),
    Clear,
    BudgetSpent,
    Displaced,
}
pub struct CompressionHold {
    key: String,
    generation: u64,
    started: f64,
    observed: Option<Observed>,
    last: f64,
    broken: bool,
}
impl CompressionHold {
    pub fn new(key: &str, generation: u64, started: f64) -> Self {
        Self {
            key: key.into(),
            generation,
            started,
            observed: None,
            last: started,
            broken: false,
        }
    }
    fn after_read(&mut self, ledger: &mut Holds, holder: Option<&str>, before: f64, after: f64) {
        let Some(holder) = holder.filter(|s| !s.is_empty()) else {
            self.broken = true;
            return;
        };
        if let Some(current) = self.observed.as_mut().filter(|v| v.holder == holder) {
            if self.broken {
                self.last = after;
            } else {
                current.span(self.last, before);
                self.last = before;
            }
        } else {
            let mut entry = ledger.entry(&self.key, holder);
            if entry.pending_to > entry.until {
                let upto = entry.pending_to.min(before);
                entry.span(entry.until, upto);
                if upto >= entry.pending_to {
                    entry.pending_to = 0.;
                }
                ledger.put(&self.key, entry.clone());
            }
            self.observed = Some(entry);
            self.last = after;
        }
        self.broken = false;
    }
    /// Times are monotonic. A timed-out probe cannot establish that the lock cleared.
    pub fn poll(
        &mut self,
        ledger: &mut Holds,
        generation: u64,
        read: Option<&CompressionLockRead>,
        (before, after): (f64, f64),
        budget: Option<f64>,
        fenced: impl Fn(&str) -> bool,
    ) -> Decision {
        if generation != self.generation {
            return Decision::Displaced;
        }
        if !before.is_finite() || !after.is_finite() || after < before || before < self.started {
            return Decision::Wait(POLL_SECONDS);
        }
        if read.is_some_and(|r| !r.active) {
            ledger.spent.remove(&self.key);
            ledger.order.retain(|k| k != &self.key);
            return Decision::Clear;
        }
        self.after_read(
            ledger,
            read.and_then(|r| r.holder.as_deref()),
            before,
            after,
        );
        let Some(limit) = budget.filter(|n| n.is_finite() && *n >= 0.) else {
            return Decision::Wait(POLL_SECONDS);
        };
        let remaining = limit - (after - self.started);
        let credit = self
            .observed
            .as_ref()
            .filter(|v| !self.broken && fenced(&v.holder))
            .map_or(0., |v| v.seconds);
        if credit >= limit || remaining <= 0. {
            if let Some(mut observed) = self.observed.clone().filter(|v| fenced(&v.holder)) {
                observed.pending_to = if self.broken { 0. } else { after };
                ledger.put(&self.key, observed);
            } else if remaining > 0. {
                return Decision::Wait(POLL_SECONDS.min(remaining));
            }
            return Decision::BudgetSpent;
        }
        Decision::Wait(POLL_SECONDS.min(remaining).min(limit - credit))
    }
}

crate::native::records::snapshot! {
    CompressionLockRead {
        active,
        holder => null,
    }
}

impl Holds {
    /// Transfer an observed interval only when the same fenced holder still owns the lock.
    pub fn detach_hygiene(
        &mut self,
        key: &str,
        job: DetachedHygiene,
        wait_started: f64,
        acquired: Option<f64>,
        now: f64,
        fenced: impl Fn(&str) -> bool,
    ) -> bool {
        if key.is_empty()
            || job.holder.is_empty()
            || job.session_id.is_empty()
            || !wait_started.is_finite()
            || !now.is_finite()
            || now < wait_started
            || !fenced(&job.holder)
        {
            return false;
        }
        if self.detached.get(key).is_some_and(|current| {
            current.generation > job.generation
                || (current.generation == job.generation && current.holder != job.holder)
        }) {
            return false;
        }
        if let Some(start) = acquired.filter(|s| s.is_finite()) {
            self.note_turn_hold_observed(key, &job.holder, start.max(wait_started), now, |_| true);
        }
        self.register_detached(key, job);
        true
    }
    /// Ignore a callback if the admission has moved to a different worker.
    pub fn settle_detached(
        &mut self,
        session: &super::run_turn_hygiene::HygieneSession<'_>,
        holder: &str,
        state: &mut super::session_state::SessionState,
        now: f64,
        committed: bool,
    ) -> Result<bool, String> {
        let key = session.key;
        if !self.detached.get(key).is_some_and(|job| {
            job.session_id == session.sid
                && job.holder == holder
                && job.generation == session.generation
        }) {
            return Ok(false);
        }
        if state.persistent.owns_hygiene_attempt(session.generation) {
            if committed {
                session.store.reset_hygiene_failure_streak(key)?;
                state.persistent.hygiene_failure_streak = 0;
            } else {
                session.record_failure(state, now, super::run_turn::HygieneFailure::HoldExpired)?;
            }
        }
        self.forget_detached(key, session.generation, holder);
        Ok(true)
    }
}
