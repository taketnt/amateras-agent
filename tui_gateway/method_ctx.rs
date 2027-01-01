//! The embedding runtime is responsible for durable ownership and execution.
use super::server_requests::Answer;
use crate::gateway::{
    session_contract::AuthorityRefusal,
    session_controls::{denied, AuthorityConnection, ControlResult},
};
use serde_json::Value;
/// The host queues only work intended for this connection. Session access is
/// checked again immediately before a frame leaves the gateway.
pub enum Outgoing {
    Event {
        session: String,
        sequence: u64,
        name: String,
        payload: Value,
    },
    Request {
        session: String,
        method: String,
        params: Value,
        timeout_secs: u64,
    },
}
pub trait Handler {
    /// Sessionless profile access is opt-in. Do not call a session handler
    /// with a fabricated or empty session identifier.
    fn profile_preference(
        &mut self,
        _actor: &AuthorityConnection,
        _method: &str,
        _params: &Value,
    ) -> ControlResult {
        Err(denied())
    }
    fn next_outgoing(&mut self, _actor: &AuthorityConnection) -> Option<Outgoing> {
        None
    }
    fn owns(&self, actor: &AuthorityConnection, session: &str) -> bool;
    /// Explicitly enable individual compatibility methods for this actor.
    fn accepts(&self, _actor: &AuthorityConnection, _method: &str) -> bool {
        false
    }
    fn call(
        &mut self,
        _actor: &AuthorityConnection,
        _method: &str,
        _params: &Value,
    ) -> ControlResult {
        Err(AuthorityRefusal::new("unknown_method"))
    }
    fn activity(&mut self, _actor: &AuthorityConnection, _params: &Value) -> ControlResult<()> {
        Ok(())
    }
    fn answer(&mut self, _actor: &AuthorityConnection, _answer: Answer) {}
    fn owner(&self, actor: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        if sid.is_empty() || !self.owns(actor, sid) {
            Err(denied())
        } else {
            Ok(())
        }
    }
}

/// Mount read-only discovery alongside an existing session handler.
/// The session owner remains authoritative, including after a revocation.
pub struct WithDiscovery<'a, H> {
    host: &'a mut H,
    discovery: super::methods_tools::Discovery<'a>,
}
impl<'a, H: Handler> WithDiscovery<'a, H> {
    pub fn new(host: &'a mut H, discovery: super::methods_tools::Discovery<'a>) -> Self {
        Self { host, discovery }
    }
}
impl<H: Handler> Handler for WithDiscovery<'_, H> {
    fn owns(&self, actor: &AuthorityConnection, sid: &str) -> bool {
        self.host.owns(actor, sid)
    }
    fn owner(&self, actor: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.host.owner(actor, sid)
    }
    fn accepts(&self, actor: &AuthorityConnection, method: &str) -> bool {
        if super::methods_tools::discovery_method(method) {
            return self.discovery.accepts(actor, method);
        }
        self.host.accepts(actor, method)
    }
    fn call(&mut self, actor: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        if !super::methods_tools::discovery_method(method) {
            return self.host.call(actor, method, p);
        }
        // A catalog may contain project-specific skills even when the caller
        // omits session_id. Never let a profile-wide request bypass ownership.
        if let Some(sid) = self.discovery.session_id() {
            self.host.owner(actor, sid)?;
        }
        self.discovery.call(actor, method, p)
    }
    fn profile_preference(
        &mut self,
        actor: &AuthorityConnection,
        method: &str,
        p: &Value,
    ) -> ControlResult {
        self.host.profile_preference(actor, method, p)
    }
    fn next_outgoing(&mut self, actor: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(actor)
    }
    fn activity(&mut self, actor: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(actor, p)
    }
    fn answer(&mut self, actor: &AuthorityConnection, answer: Answer) {
        self.host.answer(actor, answer)
    }
}

use crate::{
    gateway::session_queued_controls::{
        queue_receipt, AttachmentCapture, Queue, QueueChange, QueueSnapshot,
    },
    persistence::authority::admissions::{AdmissionRepository, AdmissionStatus, SteerTransfers},
};

/// Called on the same serialized owner lane as submission and settlement.
/// The live receiver rechecks the generation before consuming the ticket.
pub trait QueueHost: Handler {
    fn queue_snapshot(&self, sid: &str) -> ControlResult<QueueSnapshot>;
    fn queue_changed(&mut self, sid: &str, change: QueueChange);
    fn deliver_queued(
        &mut self,
        sid: &str,
        generation: i64,
        admission: &str,
        message: &str,
    ) -> ControlResult<bool>;
}
/// Opt-in binding to one profile and one conversation. The owner keeps the
/// transfer ledger across frames and passes it to settlement.
pub struct WithQueue<'a, H, R: AdmissionRepository> {
    pub host: &'a mut H,
    pub queue: Queue<'a, R>,
    pub profile: &'a str,
    pub session: &'a str,
    pub transfers: &'a mut SteerTransfers,
    pub capture: Option<AttachmentCapture<'a>>,
}
impl<H: QueueHost, R: AdmissionRepository> WithQueue<'_, H, R> {
    fn snapshot(&self, actor: &AuthorityConnection) -> ControlResult<QueueSnapshot> {
        if actor.profile() != self.profile {
            return Err(denied());
        }
        self.host.owner(actor, self.session)?;
        let snapshot = self.host.queue_snapshot(self.session)?;
        snapshot.validate(actor, self.session, self.queue.epoch)?;
        Ok(snapshot)
    }
    pub fn pending(&self, actor: &AuthorityConnection) -> ControlResult {
        self.snapshot(actor)?;
        self.queue.pending(
            actor,
            &serde_json::json!({"session_id":self.session}),
            self.transfers,
        )
    }
    fn control(&mut self, actor: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        let sid = self.session;
        let before = self.snapshot(actor)?;
        let row = match method {
            "prompt.receipt" => return self.queue.receipt(actor, p),
            "prompt.resume_queue" => {
                let stored = self.queue.resume_queue(actor, p)?;
                let current = self.snapshot(actor)?;
                if current.stops == before.stops {
                    self.host
                        .queue_changed(sid, QueueChange::Resumed { stored });
                }
                return Ok(self.snapshot(actor)?.handle_value());
            }
            "prompt.replace_queued" => {
                let (row, fresh) = self.queue.replace_with_capture(actor, p, self.capture)?;
                if fresh {
                    self.host.queue_changed(
                        sid,
                        QueueChange::Replaced {
                            previous: crate::gateway::session_controls::text(&p["admission_id"])?
                                .into(),
                            current: row.admission_id.clone(),
                        },
                    )
                }
                row
            }
            "prompt.send_queued_next" => {
                let (row, kept) = self.queue.send_queued_next(actor, p)?;
                if row.status == AdmissionStatus::Queued {
                    let current = self.snapshot(actor)?;
                    self.host
                        .queue_changed(sid, before.sent_next(&current, &row.admission_id, kept));
                }
                row
            }
            "prompt.steer_queued" => {
                let generation = if before.handle.execution_state
                    == crate::gateway::session_contract::ExecutionState::Running
                {
                    before.handle.execution_generation as i64
                } else {
                    // Preserve exact receipt replays while fencing new transfers.
                    0
                };
                let mut delivered = false;
                let row = self.queue.steer_queued(
                    actor,
                    p,
                    generation,
                    self.transfers,
                    |session, g, id, message| {
                        delivered = self.host.deliver_queued(session, g, id, message)?;
                        Ok(delivered)
                    },
                )?;
                if delivered {
                    self.host.queue_changed(
                        sid,
                        QueueChange::Steered {
                            admission: row.admission_id.clone(),
                            generation,
                        },
                    )
                }
                row
            }
            _ => return Err(AuthorityRefusal::new("unknown_method")),
        };
        queue_receipt(&row, actor.profile(), self.queue.epoch)
    }
}
impl<H: QueueHost, R: AdmissionRepository> Handler for WithQueue<'_, H, R> {
    fn owns(&self, a: &AuthorityConnection, sid: &str) -> bool {
        self.host.owns(a, sid)
    }
    fn owner(&self, a: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.host.owner(a, sid)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if p["session_id"] == self.session
            && (matches!(
                m,
                "prompt.resume_queue"
                    | "prompt.send_queued_next"
                    | "prompt.replace_queued"
                    | "prompt.steer_queued"
            ) || (m == "prompt.receipt" && p["include_result"] != true))
        {
            return self.control(a, m, p);
        }
        self.host.call(a, m, p)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
}
