//! Durable queue controls. Apply on the same serialized authority lane as
//! admission and worker settlement. A delivery of unknown effect is never replayed.
use super::session_controls::{denied, invalid, text, AuthorityConnection, ControlResult};
use crate::persistence::{
    authority::admissions::{
        raise_gate, steer_replayed, AdmissionGate, AdmissionIntent, AdmissionRecord,
        AdmissionRepository, AdmissionStatus, Admit, QueuedReplacement, SteerEvidence,
        SteerTransfers, Transfer,
    },
    core::errors::{AuthorityRefusal, PersistenceError},
};
use serde_json::{json, Value};

fn stored(e: PersistenceError) -> AuthorityRefusal {
    AuthorityRefusal::new(e.refusal_reason().unwrap_or("storage_unavailable"))
}
fn unsupported() -> AuthorityRefusal {
    AuthorityRefusal::new("unsupported_control")
}
pub fn queued_controls(
    row: &AdmissionRecord,
    source: &str,
    viewer_input: bool,
) -> Vec<&'static str> {
    if row.status != AdmissionStatus::Queued
        || !matches!(source, "cli" | "tui" | "gui" | "desktop" | "acp")
    {
        return vec![];
    }
    let p = &row.payload;
    let mut controls = vec![];
    if p.keys().all(|k| {
        matches!(
            k.as_str(),
            "text" | "surface_v1" | "display_v1" | "local_operator_v1" | "cli_turn_v1"
        )
    }) && p
        .get("cli_turn_v1")
        .is_none_or(|v| v == &json!({}) || v == &json!({"clarify_batch":true}))
        && !p.get("display_v1").is_some_and(|d| d["kind"] == "hidden")
    {
        if let Some(t) = p
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !t.starts_with('/') && p.get("display_v1").is_none_or(|d| d["reply_to"].is_null()) {
                controls.push("steer")
            }
            controls.push("replace")
        }
    }
    if viewer_input {
        controls.push("send_next")
    }
    controls
}
pub struct Queue<'a, R: AdmissionRepository> {
    pub repo: &'a R,
    pub epoch: i64,
    pub gate: AdmissionGate<'a>,
    pub source: &'a str,
    pub viewer_input: &'a dyn Fn(&AdmissionRecord) -> bool,
}
impl<R: AdmissionRepository> Queue<'_, R> {
    fn owned(&self, c: &AuthorityConnection, p: &Value) -> ControlResult<AdmissionRecord> {
        let sid = c.session(p, "session:control")?;
        raise_gate(self.gate)?;
        let row = self
            .repo
            .get(text(&p["admission_id"])?)
            .map_err(stored)?
            .ok_or_else(|| AuthorityRefusal::new("not_found"))?;
        if row.target_session_id != sid
            || (row.principal_id != c.subject() && !c.allows("session:operator"))
        {
            return Err(denied());
        }
        Ok(row)
    }
    fn check(&self, row: &AdmissionRecord, verb: &str) -> ControlResult<()> {
        if row.status != AdmissionStatus::Queued {
            return Err(AuthorityRefusal::new("admission_started"));
        }
        if !queued_controls(row, self.source, (self.viewer_input)(row)).contains(&verb) {
            return Err(unsupported());
        }
        Ok(())
    }
    pub fn send_queued_next(
        &self,
        c: &AuthorityConnection,
        p: &Value,
    ) -> ControlResult<(AdmissionRecord, bool)> {
        let row = self.owned(c, p)?;
        if row.status == AdmissionStatus::Started {
            return Ok((row, false));
        }
        self.check(&row, "send_next")?;
        self.repo
            .send_next(self.epoch, &row.admission_id)
            .map_err(stored)
    }
    pub fn resume_queue(&self, c: &AuthorityConnection, p: &Value) -> ControlResult<bool> {
        let sid = c.session(p, "session:control")?;
        raise_gate(self.gate)?;
        self.repo
            .release_queue_hold(self.epoch, sid)
            .map_err(stored)
    }
    pub fn replace_queued(
        &self,
        c: &AuthorityConnection,
        p: &Value,
    ) -> ControlResult<(AdmissionRecord, bool)> {
        c.authorize("session:submit", p)?;
        let row = self.owned(c, p)?;
        let request = text(&p["request_id"])?;
        if row.request_id == request {
            return Err(invalid());
        }
        let existing = self
            .repo
            .find(c.subject(), &row.target_session_id, request)
            .map_err(stored)?;
        if existing.is_none() {
            self.check(&row, "replace")?
        } else if row.status != AdmissionStatus::Terminal
            || row.outcome.as_deref() != Some("cancelled")
        {
            return Err(AuthorityRefusal::new("admission_conflict"));
        }
        let mut payload = row.payload.clone();
        payload.insert("text".into(), json!(text(&p["text"])?));
        self.repo
            .admit(Admit {
                epoch: self.epoch,
                principal_id: c.subject(),
                session_id: &row.target_session_id,
                request_id: request,
                payload: &payload,
                intent: AdmissionIntent::Queue,
                gate: self.gate,
                replaces: Some(QueuedReplacement {
                    admission_id: row.admission_id,
                }),
                supersedes: None,
                api_target: None,
                rewrite: None,
                hosted: None,
                fold: None,
                resumes_hold: false,
                inherits_hold_from: None,
                hold_result: None,
            })
            .map_err(stored)
    }
    /// The receiver must recheck the live generation under its event lock.
    /// Only an explicit rejection permits returning the row to the queue.
    pub fn steer_queued(
        &self,
        c: &AuthorityConnection,
        p: &Value,
        generation: i64,
        transfers: &mut SteerTransfers,
        receive: impl FnOnce(&str, i64, &str, &str) -> ControlResult<bool>,
    ) -> ControlResult<AdmissionRecord> {
        let row = self.owned(c, p)?;
        if steer_replayed(row.status, row.outcome.as_deref()) {
            return Ok(row);
        }
        self.check(&row, "steer")?;
        let id = row.admission_id.as_str();
        if generation < 1 || transfers.contains_key(id) {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        let message = row
            .payload
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let (committed, fresh) = self
            .repo
            .steer(self.epoch, id, generation)
            .map_err(stored)?;
        if !fresh {
            return Ok(committed);
        }
        transfers.insert(id.into(), Transfer::Evidence(SteerEvidence::Unknown));
        match receive(&row.target_session_id, generation, id, message) {
            Ok(true) => {
                transfers.insert(id.into(), Transfer::Confirmed(true));
                Ok(committed)
            }
            Ok(false) => {
                if !self
                    .repo
                    .revert_steer(self.epoch, id, generation)
                    .map_err(stored)?
                {
                    return Err(AuthorityRefusal::new("unknown_execution"));
                }
                transfers.remove(id);
                Err(AuthorityRefusal::new("steer_unavailable"))
            }
            Err(e) => Err(e),
        }
    }
    pub fn pending_rows(
        &self,
        c: &AuthorityConnection,
        p: &Value,
        transfers: &SteerTransfers,
    ) -> ControlResult<Vec<AdmissionRecord>> {
        let sid = c.session(p, "session:read")?;
        let mut rows = self.repo.list(sid, true).map_err(stored)?;
        for id in transfers.keys() {
            if let Some(row) = self.repo.get(id).map_err(stored)? {
                if row.target_session_id == sid
                    && row.status == AdmissionStatus::Terminal
                    && row.outcome.as_deref() == Some("steering")
                    && !rows.iter().any(|r| r.admission_id == row.admission_id)
                {
                    rows.push(row)
                }
            }
        }
        rows.retain(|r| r.principal_id == c.subject() || c.allows("session:operator"));
        rows.sort_by_key(|r| r.seq);
        Ok(rows)
    }
}

crate::native::inputs::fields! {
    Payload {
        cli_turn_v1 => {},
        display_v1 || {},
        text,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        payload || {},
        status,
    }
}

crate::native::inputs::required! {
    Params {
        admission_id,
    }
    Row {
        admission_id,
        generation,
        outcome,
        payload,
        request_id,
        status,
        target_session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Await {
        replace ["replace"],
        send_next ["send_next"],
        steer ["steer"],
    }
    RequestParams {
        clarify_batch ["clarify_batch"],
    }
}

crate::native::inputs::edits! {
    RequestParams {
        setdefault_clarify_batch insert ["clarify_batch"] => true,
    }
}

crate::native::inputs::checks! {
    Row {
        status_is_not_queued ["status"] ne => "queued",
    }
}
