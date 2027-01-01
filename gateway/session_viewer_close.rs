//! Persist the last viewer's close before settlement. The owner serializes changes per session.
use crate::persistence::{
    authority::{
        admissions::{AdmissionRecord, AdmissionRepository, AdmissionStatus},
        runtime::SessionRuntimeRepository,
    },
    core::errors::PersistenceError,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
pub const ORPHAN_REASONS: &[&str] = &["ws_orphan_reap", "startup_orphan_reap"];
pub const STARTUP_IDLE_S: f64 = 21600.0;
#[derive(Default)]
pub struct Viewers {
    pub subscribers: HashMap<String, String>,
    parked: HashSet<String>,
    pub history_mount: bool,
}
impl Viewers {
    pub fn park_viewers(&mut self) {
        self.parked = self.subscribers.keys().cloned().collect()
    }
    pub fn unpark_viewers(&mut self, actor: Option<&str>) {
        self.parked.retain(|key| {
            actor.is_some() && self.subscribers.get(key).map(String::as_str) != actor
        });
    }
    pub fn watched(&self) -> bool {
        self.subscribers.keys().any(|id| !self.parked.contains(id))
    }
    fn can_close(&self) -> bool {
        self.subscribers.is_empty() && !self.history_mount
    }
}
#[derive(Clone)]
pub struct PendingClose {
    pub record: String,
    pub reason: String,
    pub reset_to: Option<String>,
}
impl PendingClose {
    pub fn new(operation: &str, reason: &str, reset_to: Option<&str>) -> Self {
        let mut record = json!({"op":operation,"reason":reason});
        if let Some(id) = reset_to.filter(|s| !s.is_empty()) {
            record["reset_to"] = json!(id)
        }
        Self::from_record(record.to_string())
    }
    pub fn from_record(record: String) -> Self {
        let parsed = serde_json::from_str::<Value>(&record).unwrap_or_default();
        let reason = parsed["reason"].as_str().unwrap_or(&record).to_owned();
        let reset_to = parsed["reset_to"].as_str().map(str::to_owned);
        Self {
            record,
            reason,
            reset_to,
        }
    }
}
fn seconds(raw: &Value, default: f64) -> f64 {
    raw.as_f64()
        .or_else(|| raw.as_str()?.parse().ok())
        .unwrap_or(default)
        .max(0.0)
}
pub fn orphan_close_grace(config: &Value, default: f64, startup: bool) -> f64 {
    if let Some(v) = config["sessions"].get("orphan_end_grace_s") {
        return seconds(v, default);
    }
    let d = &config["dashboard"];
    if seconds(&d["ws_orphan_reap_grace_s"], default) == 0.0
        || startup && d["startup_orphan_sweep"] == false
    {
        0.0
    } else {
        default
    }
}
pub fn startup_orphan_delay(grace: f64, idle: f64) -> Option<f64> {
    (grace > 0.0).then(|| grace.max(STARTUP_IDLE_S - idle))
}
pub trait CloseHost {
    fn interrupt_children(&mut self, id: &str, reason: &str);
    fn resolve_abandoned(
        &mut self,
        id: &str,
        row: &AdmissionRecord,
    ) -> Result<bool, PersistenceError>;
    fn end_if_idle(&mut self, id: &str, reason: &str) -> Result<bool, PersistenceError>;
    fn finalize(&mut self, id: &str, target: &str, close: &PendingClose);
}
pub struct ViewerCloses<'a> {
    pub runtime: &'a dyn SessionRuntimeRepository,
    pub epoch: i64,
    pub pending: HashMap<String, PendingClose>,
    pub queued: VecDeque<(String, String)>,
    pub orphan_deadlines: HashMap<String, (f64, String)>,
}
impl ViewerCloses<'_> {
    pub fn arm_orphan_close(
        &mut self,
        id: &str,
        live: &Viewers,
        reason: &str,
        now: f64,
        grace: f64,
    ) {
        if grace > 0.0
            && live.can_close()
            && ORPHAN_REASONS.contains(&reason)
            && !self.pending.contains_key(id)
        {
            self.orphan_deadlines
                .insert(id.into(), (now + grace, reason.into()));
        }
    }
    pub fn cancel_orphan_close(&mut self, id: &str) {
        self.orphan_deadlines.remove(id);
    }
    pub fn close_viewer_session(
        &mut self,
        id: &str,
        live: &Viewers,
        close: PendingClose,
        host: &mut impl CloseHost,
    ) -> Result<bool, PersistenceError> {
        if !live.can_close() {
            return Ok(false);
        }
        if !ORPHAN_REASONS.contains(&close.reason.as_str()) {
            host.interrupt_children(id, &close.reason)
        }
        self.runtime
            .store_viewer_close(self.epoch, id, &close.record)?;
        self.cancel_orphan_close(id);
        self.queued.push_back((id.into(), close.record.clone()));
        self.pending.insert(id.into(), close);
        Ok(true)
    }
    pub fn rearm_persisted_closes(
        &mut self,
        viewers: &HashMap<String, Viewers>,
    ) -> Result<Vec<String>, PersistenceError> {
        let mut armed = Vec::new();
        for (id, record) in self.runtime.viewer_closes()? {
            let Some(live) = viewers.get(&id).filter(|l| !l.history_mount) else {
                continue;
            };
            if !live.subscribers.is_empty() {
                self.runtime.forget_viewer_close(self.epoch, &id, &record)?;
                continue;
            }
            self.pending
                .entry(id.clone())
                .or_insert_with(|| PendingClose::from_record(record));
            armed.push(id);
        }
        Ok(armed)
    }
    pub fn next_queued(&mut self, draining: bool) -> Option<String> {
        if draining {
            return None;
        }
        while let Some((id, record)) = self.queued.pop_front() {
            if self.pending.get(&id).is_some_and(|p| p.record == record) {
                return Some(id);
            }
        }
        None
    }
    pub fn settle_viewer_close(
        &mut self,
        id: &str,
        target: &str,
        live: &Viewers,
        repo: &impl AdmissionRepository,
        host: &mut impl CloseHost,
    ) -> Result<bool, PersistenceError> {
        let Some(close) = self.pending.get(id).cloned() else {
            return Ok(false);
        };
        if !live.can_close() {
            self.runtime
                .forget_viewer_close(self.epoch, id, &close.record)?;
            self.pending.remove(id);
            return Ok(false);
        }
        for row in repo
            .list(id, false)?
            .iter()
            .filter(|r| r.status == AdmissionStatus::Unknown)
        {
            if ORPHAN_REASONS.contains(&close.reason.as_str())
                || !host.resolve_abandoned(id, row)?
            {
                return Ok(false);
            }
        }
        if repo.ledger_busy(id, target)? {
            return Ok(false);
        }
        let ended = host.end_if_idle(id, &close.reason)?;
        if !ended && repo.ledger_busy(id, target)? {
            return Ok(false);
        }
        self.runtime
            .forget_viewer_close(self.epoch, id, &close.record)?;
        self.pending.remove(id);
        if ended {
            host.finalize(id, target, &close)
        }
        Ok(ended)
    }
}

pub fn matches_reset_reasons(value: &str) -> bool {
    matches!(value, "new_session")
}

pub const DRAIN_POLL_S: f64 = 0.5;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        reset_to,
    }
}

crate::native::inputs::required! {
    Fields {
        reason,
    }
    Sessions {
        orphan_end_grace_s,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Sessions {
        orphan_end_grace_s ["orphan_end_grace_s"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Dashboard {
        startup_orphan_sweep,
        ws_orphan_reap_grace_s,
    }
}
