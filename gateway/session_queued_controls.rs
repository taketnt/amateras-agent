//! Durable queue controls. Apply on the same serialized authority lane as
//! admission and worker settlement. A delivery of unknown effect is never replayed.
use super::session_controls::{denied, invalid, text, AuthorityConnection, ControlResult};
use super::{
    platforms::event::command_name, session_controls::fields, session_display::admit_display,
    session_queue_hold::queue_order, session_surface::admit_surface,
};
use crate::persistence::{
    authority::admissions::{
        raise_gate, steer_replayed, AdmissionGate, AdmissionIntent, AdmissionRecord,
        AdmissionRepository, AdmissionStatus, Admit, QueuedReplacement, SteerEvidence,
        SteerTransfers, Transfer,
    },
    core::errors::{AuthorityRefusal, PersistenceError},
};
use serde_json::{json, Value};
use std::path::Path;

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
            if command_name(t).is_none()
                && p.get("display_v1")
                    .is_none_or(|d| d["reply_to"].is_null() || d["reply_to"] == json!({}))
            {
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
/// Both directories come from the authenticated host. The staging path
/// must be the one used by the connection's media capture.
#[derive(Clone, Copy)]
pub struct AttachmentCapture<'a> {
    pub retained: &'a Path,
    pub staging: &'a Path,
    pub byte_limit: u64,
}
impl AttachmentCapture<'_> {
    fn capture(self, input: &Value, prior: Option<&AdmissionRecord>) -> ControlResult {
        if self.byte_limit == 0
            || !self.retained.is_absolute()
            || !self.staging.is_absolute()
            || self.staging == self.retained
        {
            return Err(invalid());
        }
        let previous = prior.map(|r| {
            (
                Value::Object(r.payload.clone()),
                r.status == AdmissionStatus::Terminal,
            )
        });
        super::session_ingress_media::admit_attachments(
            self.retained,
            self.staging,
            input,
            self.byte_limit,
            previous
                .as_ref()
                .map(|(payload, terminal)| (payload, *terminal)),
        )
    }
}

/// Build only the fields an edit is allowed to carry. Omission keeps the
/// original quote, whereas an explicit null removes it.
pub fn replacement_payload(row: &AdmissionRecord, p: &Value) -> ControlResult {
    let mut payload = json!({"text":text(&p["text"])?});
    let mut display = super::session_display::submit_display_fields(p);
    if display.get("reply_to").is_none() {
        if let Some(reply) = row
            .payload
            .get("display_v1")
            .and_then(|v| v.get("reply_to"))
            .filter(|v| !v.is_null() && **v != json!({}))
        {
            display["reply_to"] = reply.clone()
        }
    }
    let display = admit_display(&display).map_err(|_| invalid())?;
    if let Some(d) = display.get("display_v1") {
        payload["display_v1"] = d.clone()
    }
    if !p["surface"].is_null() && !matches!(p["surface"].as_str(), Some("desktop" | "tui" | "cli"))
    {
        return Err(invalid());
    }
    let surface = admit_surface(&json!({"surface":p["surface"]}))?;
    if let Some(s) = surface.get("surface_v1") {
        payload["surface_v1"] = s.clone()
    }
    if row
        .payload
        .get("cli_turn_v1")
        .is_some_and(|v| v["clarify_batch"] == true)
    {
        payload["cli_turn_v1"] = json!({"clarify_batch":true});
    }
    Ok(payload)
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
        self.replace_with_capture(c, p, None)
    }
    pub fn replace_with_capture(
        &self,
        c: &AuthorityConnection,
        p: &Value,
        capture: Option<AttachmentCapture<'_>>,
    ) -> ControlResult<(AdmissionRecord, bool)> {
        c.session(p, "session:submit")?;
        fields(
            p,
            &[
                "session_id",
                "profile",
                "admission_id",
                "request_id",
                "submission_id",
                "text",
                "surface",
                "display_kind",
                "title_preview",
                "reply_to",
                "attachments",
            ],
        )?;
        let request = match (p.get("submission_id"), p.get("request_id")) {
            (Some(id), None) | (None, Some(id)) => text(id)?,
            _ => return Err(invalid()),
        };
        text(&p["text"])?;
        if request.chars().count() > 1024 {
            return Err(invalid());
        }
        let row = self.owned(c, p)?;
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
        let mut next = replacement_payload(&row, p)?;
        if !p["attachments"].is_null() {
            let captured = capture
                .ok_or_else(unsupported)?
                .capture(&p["attachments"], existing.as_ref())?;
            next["attachments_v1"] = captured.get("attachments_v1").ok_or_else(invalid)?.clone();
        }
        let payload = next.as_object().ok_or_else(invalid)?;
        self.repo
            .admit(Admit {
                epoch: self.epoch,
                principal_id: c.subject(),
                session_id: &row.target_session_id,
                request_id: request,
                payload,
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
        if let Some(evidence) = self.interrupted_evidence(&row)? {
            let detail = match evidence {
                SteerEvidence::Consumed => "steer_evidence=consumed: a model response came back after it before the turn ended; it will not run again",
                SteerEvidence::NeedsConfirmation => "steer_evidence=needs_confirmation: the turn ended before any model response to it; it will not run again, check what changed",
                SteerEvidence::Unknown => "steer_evidence=unknown: the turn ended and its delivery could not be confirmed; it will not run again, check what changed",
            };
            return Err(AuthorityRefusal::with_context(
                "admission_started",
                Some("admission_id"),
                Some(detail),
            ));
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
        rows.retain(|r| {
            r.target_session_id == sid
                && (r.principal_id == c.subject() || c.allows("session:operator"))
        });
        rows.sort_by_key(queue_order);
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

use super::session_contract::SessionHandle;

/// Steering is stored as a terminal ledger row while its delivery is in
/// flight. A viewer must keep tracking it until the running turn settles.
pub fn queue_receipt(row: &AdmissionRecord, profile: &str, epoch: i64) -> ControlResult {
    let owner = row.owner_epoch.unwrap_or(epoch);
    if profile.is_empty()
        || row.target_session_id.is_empty()
        || row.admission_id.is_empty()
        || owner < 1
        || row.seq < 1
        || row.generation.is_some_and(|g| g < 0)
    {
        return Err(AuthorityRefusal::new("storage_unavailable"));
    }
    let steering = row.outcome.as_deref() == Some("steering");
    let status = if steering {
        "started"
    } else {
        row.status.as_str()
    };
    let outcome = if steering {
        None
    } else {
        row.outcome.as_deref()
    };
    Ok(json!({"admission_id":row.admission_id,
        "ref":{"profile_id":profile,"session_id":row.target_session_id},
        "sequence":row.seq,"status":status,"outcome":outcome,
        "authority_epoch":owner,"execution_generation":row.generation}))
}

/// Project only public fields. In particular, native input envelopes,
/// captured file paths and per-turn model overrides stay on the owner.
pub fn pending_receipt(
    row: &AdmissionRecord,
    profile: &str,
    epoch: i64,
    source: &str,
    viewer: bool,
) -> ControlResult {
    let mut out = queue_receipt(row, profile, epoch)?;
    let p = &row.payload;
    let native = p.get("native_text_v1").unwrap_or(&Value::Null);
    let public = p
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| native["event"]["text"].as_str())
        .unwrap_or_default();
    out["input_id"] = json!(row.request_id);
    out["text"] = json!(public);
    out["controls"] = json!(queued_controls(row, source, viewer));
    out["steering"] = json!(row.outcome.as_deref() == Some("steering"));
    let present = |v: &Value| match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
    };
    out["automation"] =
        json!(p.get("local_automation_v1").is_some_and(present) || present(&native["automation"]));
    if p.get("display_v1").is_some_and(|v| v["kind"] == "hidden") {
        out["display_kind"] = json!("hidden")
    }
    if let Some(label) = p.get("surface_v1").and_then(|s| s.get("client")) {
        if let Ok(client) = super::session_surface::normalized_client(label) {
            out["client"] = client
        }
    }
    Ok(out)
}

impl<R: AdmissionRepository> Queue<'_, R> {
    pub fn pending(
        &self,
        c: &AuthorityConnection,
        p: &Value,
        transfers: &SteerTransfers,
    ) -> ControlResult {
        let rows = self.pending_rows(c, p, transfers)?;
        rows.iter()
            .map(|row| {
                pending_receipt(
                    row,
                    c.profile(),
                    self.epoch,
                    self.source,
                    (self.viewer_input)(row),
                )
            })
            .collect::<ControlResult<Vec<_>>>()
            .map(Value::Array)
    }
    fn interrupted_evidence(&self, row: &AdmissionRecord) -> ControlResult<Option<SteerEvidence>> {
        if row.status == AdmissionStatus::Terminal && row.outcome.as_deref() == Some("interrupted")
        {
            self.repo.steer_evidence(&row.admission_id).map_err(stored)
        } else {
            Ok(None)
        }
    }
    pub fn receipt(&self, c: &AuthorityConnection, p: &Value) -> ControlResult {
        let sid = c.session(p, "session:read")?;
        if p["include_result"] == true {
            return Err(unsupported());
        }
        let id = text(&p["admission_id"])?;
        let row = self
            .repo
            .get(id)
            .map_err(stored)?
            .ok_or_else(|| AuthorityRefusal::new("not_found"))?;
        if row.target_session_id != sid
            || (row.principal_id != c.subject() && !c.allows("session:operator"))
        {
            return Err(denied());
        }
        let mut value = queue_receipt(&row, c.profile(), self.epoch)?;
        if let Some(evidence) = self.interrupted_evidence(&row)? {
            value["steer_evidence"] = json!(match evidence {
                SteerEvidence::Consumed => "consumed",
                SteerEvidence::NeedsConfirmation => "needs_confirmation",
                SteerEvidence::Unknown => "unknown",
            })
        }
        Ok(value)
    }
}
/// A snapshot from the session owner, captured before a queue write.
/// Stop and execution identifiers are fences, not values supplied by a client.
pub struct QueueSnapshot {
    pub handle: SessionHandle,
    pub stops: u64,
    pub running: Option<String>,
}
impl QueueSnapshot {
    pub fn validate(
        &self,
        actor: &AuthorityConnection,
        sid: &str,
        epoch: i64,
    ) -> ControlResult<()> {
        let h = &self.handle;
        if h.session_ref.profile_id != actor.profile() || h.session_ref.session_id != sid {
            return Err(denied());
        }
        if epoch < 1 || h.authority_epoch != epoch as u64 {
            return Err(AuthorityRefusal::new("stale_epoch"));
        }
        if h.instance_id.is_empty() || h.execution_generation > i64::MAX as u64 {
            return Err(invalid());
        }
        Ok(())
    }
    pub fn handle_value(&self) -> Value {
        let h = &self.handle;
        json!({"ref":{"session_id":h.session_ref.session_id,"profile_id":h.session_ref.profile_id},
            "instance_id":h.instance_id,"authority_epoch":h.authority_epoch,"revision":h.revision,
            "execution_generation":h.execution_generation,"execution_state":h.execution_state.as_str()})
    }
}

/// Apply only after a successful durable mutation. A Stop or a change of
/// running admission while the write was outstanding wins over an interrupt.
#[derive(Debug, PartialEq, Eq)]
pub enum QueueChange {
    Replaced {
        previous: String,
        current: String,
    },
    SentNext {
        admission: String,
        resume: bool,
        interrupt: Option<String>,
    },
    Resumed {
        stored: bool,
    },
    Steered {
        admission: String,
        generation: i64,
    },
}
impl QueueSnapshot {
    pub fn sent_next(&self, current: &Self, admission: &str, kept: bool) -> QueueChange {
        let resume = !kept && self.stops == current.stops;
        let interrupt = self
            .running
            .as_ref()
            .filter(|id| {
                resume
                    && current.running.as_ref() == Some(id)
                    && self.handle.execution_generation == current.handle.execution_generation
                    && id.as_str() != admission
            })
            .cloned();
        QueueChange::SentNext {
            admission: admission.into(),
            resume,
            interrupt,
        }
    }
}
