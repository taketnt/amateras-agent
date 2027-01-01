//! Serialize cancellation with admission using one table per live session.
use super::session_contract::{
    AdmissionReceipt, AdmissionStatus, AuthorityRefusal, SessionActor, SessionRef, SessionResult,
    Submission,
};
use crate::persistence::{
    authority::admissions::{
        AdmissionRecord, AdmissionRepository, AdmissionStatus as StoredStatus,
    },
    core::errors::PersistenceError,
};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
const MAX_TOMBSTONES: usize = 256;
fn stored(e: PersistenceError) -> AuthorityRefusal {
    AuthorityRefusal::new(e.refusal_reason().unwrap_or("storage_unavailable"))
}
fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::new("invalid_params")
}
pub struct CancelledInputs {
    target: SessionRef,
    epoch: u64,
    tombstones: VecDeque<(String, String)>,
}
impl CancelledInputs {
    pub fn new(target: SessionRef, epoch: u64) -> Self {
        Self {
            target,
            epoch,
            tombstones: VecDeque::new(),
        }
    }
    fn receipt(&self) -> AdmissionReceipt {
        AdmissionReceipt {
            admission_id: String::new(),
            session_ref: self.target.clone(),
            sequence: 0,
            status: AdmissionStatus::Terminal,
            outcome: Some("cancelled".into()),
            authority_epoch: self.epoch,
            execution_generation: None,
        }
    }
    fn record(&mut self, subject: &str, input: &str) {
        self.tombstones.retain(|(s, i)| s != subject || i != input);
        self.tombstones.push_back((subject.into(), input.into()));
        if self.tombstones.len() > MAX_TOMBSTONES {
            self.tombstones.pop_front();
        }
    }
    pub fn cancelled_input_receipt(
        &self,
        actor: &SessionActor,
        request: &Submission,
    ) -> Option<AdmissionReceipt> {
        (self.target == request.session_ref
            && actor.profile_id == self.target.profile_id
            && self
                .tombstones
                .iter()
                .any(|(s, i)| s == &actor.subject && i == &request.request_id))
        .then(|| self.receipt())
    }
    pub fn resolve_or_tombstone_input(
        &mut self,
        repo: &impl AdmissionRepository,
        actor: &SessionActor,
        input: &str,
    ) -> SessionResult<Result<String, AdmissionReceipt>> {
        actor.require(&self.target, "session:control")?;
        if input.is_empty() {
            return Err(invalid());
        }
        if let Some(row) = repo
            .find(&actor.subject, &self.target.session_id, input)
            .map_err(stored)?
        {
            return Ok(Ok(row.admission_id));
        }
        self.record(&actor.subject, input);
        Ok(Err(self.receipt()))
    }
    fn check(&self, actor: &SessionActor, row: &AdmissionRecord) -> SessionResult<()> {
        if row.target_session_id != self.target.session_id || row.principal_id != actor.subject {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
    /// Run on the gateway's ordered mutation lane. Interrupts are fenced by
    /// the current epoch and generation. Unknown execution is never retried.
    pub fn cancel_batch(
        &mut self,
        repo: &impl AdmissionRepository,
        actor: &SessionActor,
        inputs: &[String],
        admissions: &[String],
        mut interrupt: impl FnMut(&SessionRef, u64, i64) -> SessionResult<()>,
    ) -> SessionResult<Value> {
        actor.require(&self.target, "session:control")?;
        let epoch = i64::try_from(self.epoch).map_err(|_| invalid())?;
        if inputs.iter().chain(admissions).any(String::is_empty) {
            return Err(invalid());
        }
        let mut seen = HashSet::new();
        let mut cancelled = Vec::new();
        let mut terminal = Vec::new();
        let mut mapped = Vec::new();
        let mut ids = Vec::new();
        for input in inputs {
            if !seen.insert(input) {
                continue;
            }
            match self.resolve_or_tombstone_input(repo, actor, input)? {
                Ok(id) => {
                    ids.push(id.clone());
                    mapped.push((id, input))
                }
                Err(_) => {
                    cancelled.push(input);
                    terminal.push(input)
                }
            }
        }
        ids.extend_from_slice(admissions);
        let mut visited = HashSet::new();
        let mut rows = Vec::new();
        for id in ids {
            if !visited.insert(id.clone()) {
                continue;
            }
            if let Some(row) = repo.get(&id).map_err(stored)? {
                self.check(actor, &row)?;
                rows.push(row)
            }
        }
        let mut generations = Vec::new();
        for mut row in rows {
            if row.status == StoredStatus::Queued {
                match repo.cancel(epoch, &row.admission_id) {
                    Ok(done) => row = done,
                    Err(e) if e.refusal_reason() == Some("stale_generation") => {
                        let Some(updated) = repo.get(&row.admission_id).map_err(stored)? else {
                            continue;
                        };
                        self.check(actor, &updated)?;
                        row = updated;
                    }
                    Err(e) => return Err(stored(e)),
                }
            }
            if row.status == StoredStatus::Started && row.owner_epoch == Some(epoch) {
                if let Some(g) = row.generation.filter(|g| !generations.contains(g)) {
                    generations.push(g)
                }
            }
        }
        for generation in generations {
            if let Err(e) = interrupt(&self.target, self.epoch, generation) {
                if e.reason != "stale_generation" {
                    return Err(e);
                }
            }
        }
        for (aid, input) in mapped {
            if let Some(row) = repo.get(&aid).map_err(stored)? {
                if row.status == StoredStatus::Terminal {
                    terminal.push(input);
                    if matches!(row.outcome.as_deref(), Some("cancelled" | "interrupted")) {
                        cancelled.push(input)
                    }
                }
            }
        }
        Ok(
            json!({"admission_id":"","ref":{"session_id":self.target.session_id,"profile_id":self.target.profile_id},
            "sequence":0,"status":"terminal","outcome":"cancelled","authority_epoch":self.epoch,"execution_generation":null,
            "cancelled_input_ids":cancelled,"terminal_input_ids":terminal}),
        )
    }
}

crate::native::inputs::required! {
    Claimed {
        generation,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claimed {
        generation,
    }
}

crate::native::inputs::assign! {
    Out {
        set_cancelled_input_ids ["cancelled_input_ids"],
        set_terminal_input_ids ["terminal_input_ids"],
    }
}

crate::native::inputs::checks! {
    Claimed {
        generation_is_not_null ["generation"] ne => null,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CancelTarget {
    Input(String),
    Admission(String),
    Batch {
        inputs: Vec<String>,
        admissions: Vec<String>,
    },
}
impl CancelTarget {
    pub fn parse(p: &Value) -> SessionResult<Self> {
        use super::session_controls::{fields, text};
        fields(
            p,
            &[
                "session_id",
                "input_id",
                "admission_id",
                "input_ids",
                "admission_ids",
            ],
        )?;
        text(&p["session_id"])?;
        let single = |key: &str| {
            if p[key].is_null() {
                Ok(None)
            } else {
                text(&p[key]).map(|s| Some(s.to_owned()))
            }
        };
        let list = |key: &str| -> SessionResult<Vec<String>> {
            if p[key].is_null() {
                return Ok(vec![]);
            }
            let mut seen = HashSet::new();
            p[key]
                .as_array()
                .ok_or_else(invalid)?
                .iter()
                .filter(|v| seen.insert(v.as_str()))
                .map(|v| text(v).map(str::to_owned))
                .collect()
        };
        let input = single("input_id")?;
        let admission = single("admission_id")?;
        if !p["input_ids"].is_null() || !p["admission_ids"].is_null() {
            if input.is_some() || admission.is_some() {
                return Err(invalid());
            }
            let inputs = list("input_ids")?;
            let admissions = list("admission_ids")?;
            if inputs.is_empty() && admissions.is_empty() {
                return Err(invalid());
            }
            return Ok(Self::Batch { inputs, admissions });
        }
        match (input, admission) {
            (Some(i), None) => Ok(Self::Input(i)),
            (None, Some(a)) => Ok(Self::Admission(a)),
            _ => Err(invalid()),
        }
    }
}

impl CancelledInputs {
    pub fn matches(&self, profile: &str, sid: &str, epoch: u64) -> bool {
        self.target.profile_id == profile && self.target.session_id == sid && self.epoch == epoch
    }
    fn wire(&self) -> Value {
        json!({"admission_id":"","ref":{"session_id":self.target.session_id,"profile_id":self.target.profile_id},
         "sequence":0,"status":"terminal","outcome":"cancelled","authority_epoch":self.epoch,"execution_generation":null})
    }
    pub fn before_submit(&self, subject: &str, p: &Value) -> Option<Value> {
        if p["session_id"] != self.target.session_id {
            return None;
        }
        let id = p["submission_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| p["input_id"].as_str())?;
        self.tombstones
            .iter()
            .any(|(s, i)| s == subject && i == id)
            .then(|| self.wire())
    }

    /// The owner serializes this with submission. A lost race against a
    /// claim may stop only the generation read back from durable storage.
    pub fn cancel_target(
        &mut self,
        repo: &impl AdmissionRepository,
        actor: &SessionActor,
        target: CancelTarget,
        mut interrupt: impl FnMut(&SessionRef, u64, i64) -> SessionResult<()>,
    ) -> SessionResult<Value> {
        use super::session_queued_controls::queue_receipt;
        actor.require(&self.target, "session:control")?;
        let epoch = i64::try_from(self.epoch)
            .ok()
            .filter(|e| *e > 0)
            .ok_or_else(invalid)?;
        let id = match target {
            CancelTarget::Input(input) => {
                match self.resolve_or_tombstone_input(repo, actor, &input)? {
                    Ok(id) => id,
                    Err(_) => return Ok(self.wire()),
                }
            }
            CancelTarget::Admission(id) => id,
            CancelTarget::Batch { inputs, admissions } => {
                // Check explicit targets before recording any missing input.
                for id in &admissions {
                    if let Some(row) = repo.get(id).map_err(stored)? {
                        self.check(actor, &row)?
                    }
                }
                return self.cancel_batch(repo, actor, &inputs, &admissions, interrupt);
            }
        };
        let fetch = || {
            let r = repo
                .get(&id)
                .map_err(stored)?
                .ok_or_else(|| AuthorityRefusal::new("not_found"))?;
            self.check(actor, &r)?;
            Ok::<_, AuthorityRefusal>(r)
        };
        let stale = || AuthorityRefusal::new("stale_generation");
        let mut row = fetch()?;
        for _ in 0..2 {
            if row.status == StoredStatus::Started {
                let generation = row
                    .generation
                    .filter(|v| *v > 0 && row.owner_epoch == Some(epoch))
                    .ok_or_else(stale)?;
                if let Err(e) = interrupt(&self.target, self.epoch, generation) {
                    if e.reason != "stale_generation" {
                        return Err(e);
                    }
                }
                return queue_receipt(&fetch()?, &actor.profile_id, epoch);
            }
            match repo.cancel(epoch, &id) {
                Ok(done) => return queue_receipt(&done, &actor.profile_id, epoch),
                Err(e)
                    if row.status == StoredStatus::Queued
                        && e.refusal_reason() == Some("stale_generation") =>
                {
                    row = fetch()?
                }
                Err(e) => return Err(stored(e)),
            }
        }
        Err(stale())
    }
}
