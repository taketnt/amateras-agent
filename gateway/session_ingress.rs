//! Native input admission, recovery, explicit worker handoff and delivery.
//! The host serializes each session lane and owns every external operation.
use super::{
    session_contract::{AuthorityRefusal, SessionActor, SessionRef},
    session_envelope::{restore_native, snapshot_native, NativeHost},
    session_ingress_media::{ingress_fingerprint, reconcile_native_retry},
};
use crate::persistence::{
    authority::admissions::{
        raise_gate, AdmissionGate, AdmissionIntent, AdmissionRecord, AdmissionRepository,
        AdmissionStatus, Admit, Claim, Head, ResultRow, Settle, Settlement,
    },
    core::errors::PersistenceError,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

pub const QUEUE_FULL_REPLY: &str =
    "Too many messages are waiting. Send this again after the current reply.";
pub const ALREADY_ADMITTED_REPLY:&str="Amateras already received different content under this message ID. Send this version as a new message.";
fn refuse(reason: &str) -> PersistenceError {
    AuthorityRefusal::new(reason).into()
}
#[derive(Default)]
pub struct PauseNotices {
    last: HashMap<String, f64>,
}
impl PauseNotices {
    pub fn resume(&mut self, key: &str) {
        self.last.remove(key);
    }
    pub fn pause_notice(
        &mut self,
        key: &str,
        reason: &str,
        now: f64,
        slack: bool,
    ) -> Option<String> {
        if !now.is_finite()
            || self.last.get(key).is_some_and(|t| {
                matches!(reason, "runtime_draining" | "session_busy") || now - *t < 900.
            })
        {
            return None;
        }
        self.last.insert(key.into(), now);
        Some(match reason {
            "runtime_draining" => "Amateras is restarting. Your message is saved.".into(),
            "session_busy" => "Your message is saved until the current work finishes.".into(),
            "unknown_execution" => {
                let discard = if slack {
                    "/amateras discard"
                } else {
                    "/discard"
                };
                format!("A previous turn has an unknown outcome. Your message is saved. Use {discard} to drop the unfinished turn or /reset to start over.")
            }
            _ => "Your message is saved. This conversation is paused pending review.".into(),
        })
    }
}
pub struct NativeLane<'a, R: AdmissionRepository, H: NativeHost> {
    pub repo: &'a R,
    pub host: &'a H,
    pub actor: &'a SessionActor,
    pub target: &'a SessionRef,
    pub epoch: i64,
    pub gate: AdmissionGate<'a>,
    pub available_source: &'a Value,
    pub adapter: &'a str,
    pub media_root: &'a Path,
}
/// A successful callback means that execution has a known outcome. A
/// failure to determine whether the worker ran must return Unknown.
pub enum Execution {
    Settled(Settlement, Value),
    NotStarted,
    Unknown,
}
impl<R: AdmissionRepository, H: NativeHost> NativeLane<'_, R, H> {
    fn authorize(&self) -> ResultRow<()> {
        self.actor.require(self.target, "session:submit")?;
        if self.epoch < 1 || self.adapter.is_empty() {
            return Err(refuse("invalid_params"));
        }
        raise_gate(self.gate)?;
        Ok(())
    }
    fn restore(&self, payload: &Value) -> ResultRow<Value> {
        Ok(restore_native(
            self.host,
            payload,
            &self.target.session_id,
            self.available_source,
            self.adapter,
        )?)
    }
    /// Capture under the authenticated transport callback. Raw messages are
    /// included in the fingerprint only and are not written to the ledger.
    pub fn admit_message(
        &self,
        event: &Value,
        request_id: &str,
        raw: Option<&Value>,
    ) -> ResultRow<(AdmissionRecord, bool)> {
        self.authorize()?;
        if request_id.trim().is_empty() {
            return Err(refuse("invalid_params"));
        }
        let sid = self.target.session_id.as_str();
        let principal = self.actor.subject.as_str();
        let captured = snapshot_native(self.host, event)?;
        let mut payload = reconcile_native_retry(
            self.repo,
            principal,
            sid,
            request_id,
            captured,
            raw,
            self.media_root,
        )?;
        let fingerprint = ingress_fingerprint(&payload, raw)?;
        payload["native_text_v1"]["ingress_sha256"] = json!(fingerprint);
        let object = payload
            .as_object()
            .ok_or_else(|| refuse("invalid_params"))?;
        if let Some(row) = self.repo.retired_replay(
            self.epoch,
            principal,
            sid,
            request_id,
            object,
            AdmissionIntent::Queue,
        )? {
            return Ok((row, false));
        }
        if let Some(existing) = self.repo.find(principal, sid, request_id)? {
            let old = Value::Object(existing.payload.clone());
            if old == payload && existing.status == AdmissionStatus::Terminal {
                return Ok((existing, false));
            }
        }
        self.restore(&payload)?;
        self.repo.admit(Admit {
            epoch: self.epoch,
            principal_id: principal,
            session_id: sid,
            request_id,
            payload: object,
            intent: AdmissionIntent::Queue,
            gate: self.gate,
            replaces: None,
            supersedes: None,
            api_target: None,
            rewrite: None,
            hosted: None,
            fold: None,
            resumes_hold: false,
            inherits_hold_from: None,
            hold_result: None,
        })
    }
    pub fn dispatch_shared_busy(
        &self,
        event: &Value,
        request_id: &str,
        stop_epoch: u64,
    ) -> ResultRow<(AdmissionRecord, bool)> {
        if event
            .get("_burst_stop_epoch")
            .is_some_and(|v| v.as_u64() != Some(stop_epoch))
        {
            return Err(
                AuthorityRefusal::with_context("stale_generation", Some("route"), None).into(),
            );
        }
        self.admit_message(event, request_id, None)
    }
    /// Claim exactly the intended head. Repeated observations of a started,
    /// terminal or unknown row cannot start another execution.
    pub fn execute_admission(
        &self,
        id: &str,
        private_lane_available: bool,
        execute: impl FnOnce(&Value, &AdmissionRecord) -> Execution,
    ) -> ResultRow<AdmissionRecord> {
        self.authorize()?;
        let sid = &self.target.session_id;
        let row = self.repo.get(id)?.ok_or_else(|| refuse("not_found"))?;
        if &row.target_session_id != sid
            || row.principal_id != self.actor.subject
            || !row.payload.contains_key("native_text_v1")
        {
            return Err(refuse("permission_denied"));
        }
        if row.status != AdmissionStatus::Queued {
            return Ok(row);
        }
        let payload = Value::Object(row.payload);
        let event = self.restore(&payload)?;
        let Claim::Claimed(claim) =
            self.repo
                .claim(self.epoch, sid, self.gate, Head::Exact(id), &[])?
        else {
            return Err(refuse("admission_conflict"));
        };
        let generation = claim
            .record
            .generation
            .ok_or_else(|| refuse("stale_generation"))?;
        let give_back = || {
            self.repo
                .return_claim(self.epoch, id, generation, claim.queued_owner_epoch, None)
        };
        if claim.record.owner_epoch != Some(self.epoch)
            || claim.record.admission_id != id
            || claim.record.target_session_id != *sid
            || claim.record.principal_id != self.actor.subject
            || payload.as_object() != Some(&claim.record.payload)
        {
            give_back()?;
            return Err(refuse("admission_conflict"));
        }
        if let Err(e) = self.authorize() {
            give_back()?;
            return Err(e);
        }
        let outcome = if payload["native_text_v1"]["private_reply"] == true
            && !private_lane_available
        {
            Execution::Settled(
                Settlement::Rejected,
                json!({"result":{"failed":true,"completed":false,
                "final_response":"Private response unavailable. This command was not run."},"usage":{}}),
            )
        } else {
            execute(&event, &claim.record)
        };
        match outcome {
            Execution::NotStarted => give_back(),
            Execution::Settled(outcome, result) if result.is_object() => self.repo.settle(
                self.epoch,
                id,
                generation,
                Settle {
                    outcome,
                    result: result.as_object().cloned(),
                    transfers: None,
                    boundary: None,
                },
            ),
            _ => {
                self.repo.mark_unknown(self.epoch, id, generation, None)?;
                self.repo.get(id)?.ok_or_else(|| refuse("not_found"))
            }
        }
    }
}
#[derive(Default)]
pub struct DeliveryState {
    waiters: HashSet<String>,
    pending: HashMap<String, Value>,
    held: HashMap<String, Value>,
    completed: HashSet<String>,
}
pub enum Delivery {
    Waiter(Value),
    Adapter(Value),
    Pending,
    AlreadyDelivered,
}
impl DeliveryState {
    pub fn register_waiter(&mut self, id: &str) -> bool {
        !self.completed.contains(id) && self.waiters.insert(id.into())
    }
    pub fn detach_waiter(&mut self, id: &str) {
        self.waiters.remove(id);
    }
    pub fn retain_unsettled_delivery(&mut self, id: &str, response: Value, marker: Option<Value>) {
        if self.completed.contains(id) {
            return;
        }
        self.pending.entry(id.into()).or_insert(response);
        if let Some(m) = marker {
            self.held.entry(id.into()).or_insert(m);
        }
    }
    /// Transfer ownership to exactly one sink. Adapter delivery is bracketed
    /// by the host's delivery ledger. No implicit retry occurs here.
    pub fn deliver_settled(&mut self, row: &AdmissionRecord) -> (Delivery, Option<Value>) {
        let id = &row.admission_id;
        if self.completed.contains(id) {
            return (Delivery::AlreadyDelivered, None);
        }
        if row.status != AdmissionStatus::Terminal || row.outcome.as_deref() == Some("steering") {
            return (Delivery::Pending, None);
        }
        let Some(response) = self.pending.remove(id) else {
            return (Delivery::Pending, None);
        };
        self.completed.insert(id.clone());
        let action = if self.waiters.remove(id) {
            Delivery::Waiter(response)
        } else {
            Delivery::Adapter(response)
        };
        (action, self.held.remove(id))
    }
    pub fn retire(&mut self, id: &str) {
        self.waiters.remove(id);
        self.pending.remove(id);
        self.held.remove(id);
        self.completed.remove(id);
    }
}

pub fn matches_content_clauses(value: &str) -> bool {
    matches!(
        value,
        "text"
            | "auto_skill"
            | "channel_prompt"
            | "channel_context"
            | "reply_expected"
            | "media_urls"
            | "media_types"
            | "media_text_inlined"
            | "media_types_length"
            | "media_text_inlined_length"
            | "media_filenames"
            | "media_filenames_length"
    )
}

crate::native::inputs::fields! {
    Payload {
        unattended,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        type_field ["type"],
    }
    Row {
        generation,
    }
}

pub const PAUSE_RENOTIFY_INTERVAL_SECONDS: f64 = 900.0;

crate::native::inputs::required! {
    Captured {
        session_usage,
    }
    Part {
        text,
    }
    Prepared {
        content,
    }
    Row {
        admission_id,
        generation,
        payload,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Captured {
        session_usage ["session_usage"],
    }
    Payload {
        kanban_card_v1 ["kanban_card_v1"],
        native_text_v1 ["native_text_v1"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Captured {
        result,
    }
}

crate::native::inputs::checks! {
    Part {
        type_is_text ["type"] eq => "text",
    }
}
