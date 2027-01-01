//! One hold state per live session, serialized with admission and Stop.
use super::session_contract::{AuthorityRefusal, SessionActor, SessionRef};
use crate::persistence::authority::admissions::{
    AdmissionIntent, AdmissionRecord, AdmissionRepository, AdmissionStatus, ResultRow,
};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Default)]
struct Reservation {
    principal: String,
    replaces: Option<String>,
    stopped: u64,
    callers: Vec<u64>,
    writes: Vec<u64>,
}
#[derive(Default)]
pub struct QueueHold {
    held: BTreeSet<String>,
    reserved: BTreeMap<String, Reservation>,
    stops: u64,
    version: u64,
}
pub fn queue_order(row: &AdmissionRecord) -> (bool, bool, i64) {
    let q = row.status == AdmissionStatus::Queued;
    (q, q && row.intent != AdmissionIntent::Redirect, row.seq)
}
pub fn next_queued(rows: &[AdmissionRecord]) -> Option<&AdmissionRecord> {
    rows.iter()
        .filter(|r| r.status == AdmissionStatus::Queued)
        .min_by_key(|r| queue_order(r))
}
impl QueueHold {
    pub fn stops(&self) -> u64 {
        self.stops
    }
    pub fn is_held(&self, key: &str) -> bool {
        self.held.contains(key)
            || self.reserved.get(key).is_some_and(|r| {
                r.stopped != 0
                    || r.replaces
                        .as_ref()
                        .is_some_and(|old| self.held.contains(old))
            })
    }
    pub fn queue_held(&self, rows: &[AdmissionRecord]) -> bool {
        rows.iter()
            .any(|r| r.status == AdmissionStatus::Queued && self.is_held(&r.request_id))
    }
    pub fn reserve(
        &mut self,
        key: &str,
        principal: &str,
        replaces: Option<String>,
    ) -> ResultRow<()> {
        if key.is_empty() || principal.is_empty() || self.reserved.contains_key(key) {
            return Err(AuthorityRefusal::new("admission_conflict").into());
        }
        self.reserved.insert(
            key.into(),
            Reservation {
                principal: principal.into(),
                replaces,
                ..Default::default()
            },
        );
        Ok(())
    }
    pub fn in_flight(&mut self, key: &str, principal: &str) -> ResultRow<u64> {
        if !self.reserved.contains_key(key) {
            self.reserve(key, principal, None)?
        }
        let r = self.reserved.get_mut(key).unwrap();
        if r.principal != principal {
            return Err(AuthorityRefusal::new("permission_denied").into());
        }
        r.callers.push(self.stops);
        Ok(self.stops)
    }
    pub fn start_write(&mut self, key: &str, stops: u64) {
        if let Some(r) = self.reserved.get_mut(key) {
            if r.callers.contains(&stops) {
                r.writes.push(stops);
            }
        }
    }
    fn left(&mut self, key: &str, stops: u64, write: bool) {
        let Some(r) = self.reserved.get_mut(key) else {
            return;
        };
        let list = if write { &mut r.writes } else { &mut r.callers };
        if let Some(i) = list.iter().position(|s| *s == stops) {
            list.swap_remove(i);
        }
        if let Some(first) = r.callers.iter().chain(&r.writes).min() {
            if *first >= r.stopped {
                r.stopped = 0
            }
        } else {
            self.reserved.remove(key);
        }
    }
    pub fn finish_call(&mut self, key: &str, stops: u64) {
        self.left(key, stops, false)
    }
    pub fn retire(&mut self, key: &str, stops: u64, committed: bool) {
        if !committed {
            self.left(key, stops, true);
            return;
        }
        if self.is_held(key) {
            self.held.insert(key.into());
        }
        self.reserved.remove(key);
    }
    pub fn inherit_stored(&mut self, key: &str, held: bool) {
        if held {
            self.held.insert(key.into());
        }
    }
    pub fn hold(
        &mut self,
        rows: &[AdmissionRecord],
        generation: i64,
        transfers: &[AdmissionRecord],
    ) -> BTreeMap<String, String> {
        let queued: BTreeMap<_, _> = rows
            .iter()
            .filter(|r| {
                r.status == AdmissionStatus::Queued
                    || r.status == AdmissionStatus::Started
                        && r.generation.unwrap_or(0) > generation
            })
            .chain(
                transfers
                    .iter()
                    .filter(|r| r.generation == Some(generation)),
            )
            .map(|r| (r.admission_id.clone(), r.request_id.clone()))
            .collect();
        if !queued.is_empty() || self.reserved.values().any(|r| r.replaces.is_none()) {
            self.stops += 1;
            for r in self.reserved.values_mut().filter(|r| r.replaces.is_none()) {
                r.stopped = self.stops;
            }
            self.held.extend(queued.values().cloned());
        }
        queued
    }
    pub fn store_hold(
        &self,
        repo: &impl AdmissionRepository,
        epoch: i64,
        sid: &str,
        queued: &BTreeMap<String, String>,
    ) -> ResultRow<()> {
        let mut ids = self.held.clone();
        for (key, r) in &self.reserved {
            if self.is_held(key) && repo.find(&r.principal, sid, key)?.is_some() {
                ids.insert(key.clone());
            }
        }
        if !ids.is_empty() {
            repo.hold_queue(epoch, sid, &ids.into_iter().collect::<Vec<_>>())?;
        }
        for (admission, key) in queued {
            if !self.is_held(key) {
                continue;
            }
            if let Some(r) = repo.get(admission)? {
                if r.status == AdmissionStatus::Queued
                    && r.target_session_id != sid
                    && r.request_id == *key
                {
                    repo.hold_queue(epoch, &r.target_session_id, std::slice::from_ref(key))?;
                }
            }
        }
        Ok(())
    }
    pub fn restore(&mut self, repo: &impl AdmissionRepository, sid: &str) -> ResultRow<()> {
        self.held.extend(repo.queue_hold(sid)?);
        self.version += 1;
        Ok(())
    }
    pub fn drain_holds_head(
        &mut self,
        repo: &impl AdmissionRepository,
        sid: &str,
        first: Option<&AdmissionRecord>,
    ) -> ResultRow<bool> {
        if first.is_some() && self.version == 0 {
            self.restore(repo, sid)?
        }
        Ok(first.is_some_and(|r| self.is_held(&r.request_id)))
    }
    pub fn resume_queue(
        &mut self,
        repo: &impl AdmissionRepository,
        epoch: i64,
        actor: &SessionActor,
        target: &SessionRef,
        stops: u64,
    ) -> ResultRow<bool> {
        actor.require(target, "session:control")?;
        if self.stops != stops {
            return Ok(false);
        }
        let stored = repo.release_queue_hold(epoch, &target.session_id)?;
        Ok(self.apply_release(stops, stored))
    }
    /// Apply a release already committed on the queue owner's lane.
    pub fn apply_release(&mut self, stops: u64, stored: bool) -> bool {
        if self.stops != stops
            || (!stored && self.held.is_empty() && self.reserved.values().all(|r| r.stopped == 0))
        {
            return false;
        }
        self.held.clear();
        for r in self.reserved.values_mut() {
            r.stopped = 0
        }
        self.version += 1;
        true
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        intent,
        seq => 0,
    }
}

crate::native::inputs::required! {
    First {
        request_id,
    }
    Row {
        admission_id,
        generation,
        input_id,
        request_id,
        status,
    }
}

crate::native::inputs::checks! {
    Row {
        intent_is_not_redirect ["intent"] ne => "redirect",
    }
}

/// Snapshot the durable candidates before the stop. No write is performed
/// until the host confirms that this generation was actually stopped.
pub struct StopCandidates {
    session: String,
    generation: i64,
    epoch: i64,
    rows: Vec<AdmissionRecord>,
    transfers: Vec<AdmissionRecord>,
}
impl StopCandidates {
    pub fn read(
        repo: &impl AdmissionRepository,
        sid: &str,
        epoch: i64,
        generation: i64,
        transfers: &crate::persistence::authority::admissions::SteerTransfers,
    ) -> ResultRow<Self> {
        if sid.trim().is_empty() || epoch < 1 || generation < 1 {
            return Err(AuthorityRefusal::new("invalid_params").into());
        }
        let rows = repo
            .list(sid, true)?
            .into_iter()
            .filter(|r| r.target_session_id == sid)
            .collect();
        let mut tickets = Vec::new();
        for id in transfers.keys() {
            if let Some(row) = repo.get(id)? {
                if row.target_session_id == sid
                    && row.owner_epoch == Some(epoch)
                    && row.generation == Some(generation)
                    && row.status == AdmissionStatus::Terminal
                    && row.outcome.as_deref() == Some("steering")
                {
                    tickets.push(row)
                }
            }
        }
        Ok(Self {
            session: sid.into(),
            epoch,
            generation,
            rows,
            transfers: tickets,
        })
    }
    pub fn arm(self, hold: &mut QueueHold, repo: &impl AdmissionRepository) -> ResultRow<bool> {
        let before = hold.stops();
        let queued = hold.hold(&self.rows, self.generation, &self.transfers);
        if hold.stops() == before {
            return Ok(false);
        }
        hold.store_hold(repo, self.epoch, &self.session, &queued)?;
        Ok(true)
    }
}
