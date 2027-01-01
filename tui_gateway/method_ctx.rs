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
    fn reload_skills(&mut self, _a: &AuthorityConnection, _p: &Value) -> ControlResult {
        Err(AuthorityRefusal::new("unknown_method"))
    }
    fn approval_replay(
        &mut self,
        _a: &AuthorityConnection,
        _p: &Value,
        _ack: bool,
    ) -> ControlResult {
        Err(AuthorityRefusal::new("unknown_method"))
    }
    /// Only a session owner can bind a process registry and a live child roster.
    fn session_job(
        &mut self,
        _actor: &AuthorityConnection,
        _method: &str,
        _params: &Value,
    ) -> ControlResult {
        Err(AuthorityRefusal::new("unknown_method"))
    }
    /// A dedicated owner path. Never forward a reload to a legacy handler.
    fn reload_mcp(&mut self, _actor: &AuthorityConnection, _params: &Value) -> ControlResult {
        Err(AuthorityRefusal::new("unknown_method"))
    }
    /// Import has no subscription yet. Only an explicit creation handler may accept it.
    fn import_sessions(
        &mut self,
        _actor: &AuthorityConnection,
        _params: &Value,
    ) -> Option<ControlResult> {
        None
    }
    /// A removed session can only be reached for a verified delete retry.
    fn can_replay_delete(&self, _actor: &AuthorityConnection, _params: &Value) -> bool {
        false
    }
    fn clarifications(&self, _actor: &AuthorityConnection) -> Option<Clarifications<'_>> {
        None
    }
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
    fn reload_skills(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        let sid = a.session(p, "session:control")?;
        self.discovery.rescan(a, p, || self.host.owner(a, sid))
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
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
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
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

use crate::{
    gateway::{
        session_controls::{fields, invalid, text},
        session_detached_workers::expired_hold,
        session_input_cancel::{CancelTarget, CancelledInputs},
        session_queue_batch::unknown_group,
        session_results::{admission_result, attach_result, captured_resolution},
    },
    persistence::{
        authority::admissions::{raise_gate, AdmissionRecord},
        core::errors::PersistenceError,
        workers::executions::DetachedStatus,
    },
};
use std::collections::BTreeMap;

fn storage(e: PersistenceError) -> AuthorityRefusal {
    AuthorityRefusal::new(e.refusal_reason().unwrap_or("storage_unavailable"))
}
fn stale() -> AuthorityRefusal {
    AuthorityRefusal::new("stale_generation")
}

/// The owner supplies snapshots from the same serialized lane as the queue.
/// A pending capture is read non-destructively until resolution commits.
pub trait RecoveryHost: QueueHost {
    fn stop_claim(&mut self, sid: &str, epoch: u64, generation: i64) -> ControlResult<()>;
    fn cancelled(&mut self, sid: &str, target: &CancelTarget, receipt: &Value);
    fn pending_capture(&self, sid: &str, leader: &str) -> ControlResult<Option<Value>>;
    fn filter_result(&self, text: &str) -> String;
    fn resolved(&mut self, sid: &str, leader: &AdmissionRecord, members: &[AdmissionRecord]);
    fn publication(
        &self,
        _sid: &str,
        _id: &str,
    ) -> ControlResult<Option<crate::gateway::session_results::ReceiptPublication>> {
        Ok(None)
    }
    /// Only an already public, compacted result may be returned here.
    fn shown_result(&self, _sid: &str, _id: &str) -> ControlResult<Option<Value>> {
        Ok(None)
    }
    fn detached_holds(&self, _sid: &str, _epoch: u64) -> ControlResult<BTreeMap<String, Value>> {
        Ok(BTreeMap::new())
    }
    /// Join an existing inspection if one is running. The owner verifies
    /// the reservation again before reattaching or releasing the worker.
    fn inspect_hold(
        &mut self,
        _sid: &str,
        _epoch: u64,
        _hold: &Value,
    ) -> ControlResult<DetachedStatus> {
        Ok(DetachedStatus::Missing)
    }
}
pub struct WithRecovery<'a, H, R: AdmissionRepository> {
    pub inner: WithQueue<'a, H, R>,
    pub cancelled: &'a mut CancelledInputs,
    pub transport: &'a str,
    pub now: f64,
}
impl<H: RecoveryHost, R: AdmissionRepository> WithRecovery<'_, H, R> {
    fn receipt(&self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        fields(p, &["session_id", "admission_id", "include_result"])?;
        if !p["include_result"].is_null() && !p["include_result"].is_boolean() {
            return Err(invalid());
        }
        let mut query = p.clone();
        query["include_result"] = Value::Bool(false);
        let q = &self.inner;
        let mut out = q.queue.receipt(a, &query)?;
        let id = text(&p["admission_id"])?;
        let visible = q
            .host
            .publication(q.session, id)?
            .is_some_and(|state| state.project(&mut out));
        if p["include_result"] == true && out["status"] == "terminal" {
            let shown = if visible {
                q.host.shown_result(q.session, id)?
            } else {
                None
            };
            let saved = admission_result(q.queue.repo, id)
                .map_err(storage)?
                .map(Value::Object);
            attach_result(&mut out, saved, shown).map_err(storage)?;
        }
        Ok(out)
    }
    fn recover(&mut self, a: &AuthorityConnection, p: &Value, inspect: bool) -> ControlResult {
        fields(p, &["session_id", "admission_id", "execution_generation"])?;
        let id = text(&p["admission_id"])?;
        let generation = p["execution_generation"]
            .as_i64()
            .filter(|g| *g > 0)
            .ok_or_else(invalid)?;
        let q = &mut self.inner;
        let sid = q.session;
        let epoch = q.queue.epoch;
        let repo = q.queue.repo;
        // Verify read access to the requested ticket before consulting any
        // live state belonging to a batch leader or a detached execution.
        q.queue
            .receipt(a, &serde_json::json!({"session_id":sid,"admission_id":id}))?;
        let group = unknown_group(repo, sid, id, generation).map_err(storage)?;
        if inspect {
            let leader = group.first().ok_or_else(stale)?;
            let holds = q.host.detached_holds(sid, epoch as u64)?;
            let hold = expired_hold(&holds, sid, &leader.admission_id, generation, self.now)
                .ok_or_else(stale)?;
            let status = q.host.inspect_hold(sid, epoch as u64, hold)?;
            if matches!(status, DetachedStatus::Missing) {
                return Err(stale());
            }
            return Ok(serde_json::json!({"status":status.as_str()}));
        }
        let mut captured = None;
        let leader_id = if let Some(first) = group.first() {
            if first.owner_epoch == Some(epoch) {
                if let Some(full) = q.host.pending_capture(sid, &first.admission_id)? {
                    captured = Some(
                        captured_resolution(first, full, &|s| q.host.filter_result(s))
                            .map_err(storage)?,
                    );
                }
            }
            first.admission_id.as_str()
        } else {
            id
        };
        let done = repo
            .resolve_unknown(epoch, leader_id, generation, None, captured, false)
            .map_err(storage)?;
        if !group.is_empty() {
            q.host.resolved(sid, &done, &group)
        }
        if leader_id == id {
            return queue_receipt(&done, q.profile, epoch);
        }
        q.queue.receipt(a, p)
    }
    fn route(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        let sid = self.inner.session;
        let epoch = self.inner.queue.epoch;
        self.inner.snapshot(a)?;
        if m == "prompt.receipt" {
            return self.receipt(a, p);
        }
        if !self.cancelled.matches(a.profile(), sid, epoch as u64) {
            return Err(stale());
        }
        if m == "prompt.submit" {
            a.session(p, "session:submit")?;
            if let Some(v) = self.cancelled.before_submit(a.subject(), p) {
                return Ok(v);
            }
            return self.inner.call(a, m, p);
        }
        let actor = a.control_actor(p, self.transport)?;
        raise_gate(self.inner.queue.gate)?;
        match m {
            "prompt.cancel" => {
                let target = CancelTarget::parse(p)?;
                let host = &mut self.inner.host;
                let receipt = self.cancelled.cancel_target(
                    self.inner.queue.repo,
                    &actor,
                    target.clone(),
                    |r, e, g| host.stop_claim(&r.session_id, e, g),
                )?;
                host.cancelled(sid, &target, &receipt);
                Ok(receipt)
            }
            "prompt.resolve_unknown" => self.recover(a, p, false),
            "prompt.recheck_detached_hold" => self.recover(a, p, true),
            _ => Err(invalid()),
        }
    }
}
impl<H: RecoveryHost, R: AdmissionRepository> Handler for WithRecovery<'_, H, R> {
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.inner.clarifications(a)
    }
    fn owns(&self, a: &AuthorityConnection, sid: &str) -> bool {
        self.inner.owns(a, sid)
    }
    fn owner(&self, a: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.inner.owner(a, sid)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.inner.accepts(a, m)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if p["session_id"] == self.inner.session
            && matches!(
                m,
                "prompt.receipt"
                    | "prompt.cancel"
                    | "prompt.resolve_unknown"
                    | "prompt.recheck_detached_hold"
                    | "prompt.submit"
            )
        {
            return self.route(a, m, p);
        }
        self.inner.call(a, m, p)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.inner.profile_preference(a, m, p)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.inner.next_outgoing(a)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.inner.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.inner.answer(a, answer)
    }
}

use crate::gateway::{
    session_pending_controls::{PendingControls, Response},
    session_server_requests::{Scope, ServerRequests},
};
use std::sync::Mutex;

/// One viewer of an owner-maintained batch. The mutex is never held
/// while talking to the client or resolving a local approval.
#[derive(Clone, Copy)]
pub struct Clarifications<'a> {
    pub scope: &'a Scope,
    pub transport: u64,
    pub requests: &'a Mutex<ServerRequests>,
}
impl Clarifications<'_> {
    fn lock(&self) -> ControlResult<std::sync::MutexGuard<'_, ServerRequests>> {
        self.requests
            .lock()
            .map_err(|_| AuthorityRefusal::new("runtime_unavailable"))
    }
    pub fn open(&self, a: &AuthorityConnection) -> ControlResult<Vec<Value>> {
        let viewer = a.request_viewer(self.scope, self.transport);
        Ok(self.lock()?.open_requests(&viewer))
    }
    pub fn answer(&self, a: &AuthorityConnection, frame: &Value) -> ControlResult<bool> {
        let viewer = a.request_viewer(self.scope, self.transport);
        Ok(self.lock()?.resolve_checked(&viewer, frame))
    }
    pub fn lock_answer(&self, a: &AuthorityConnection, params: &Value) -> ControlResult {
        let mut requests = self.lock()?;
        a.lock_answer(&mut requests, self.scope, self.transport, params)
    }
}

/// The owner checks the current stream incarnation and arbitrates races
/// with native UI responses on the same prompt. Never resolve by FIFO.
pub trait PromptResolver {
    fn current(&self, scope: &Scope, generation: i64) -> bool;
    fn pending(&self, id: &str) -> bool;
    fn resolve(
        &mut self,
        subject: &str,
        sid: &str,
        generation: i64,
        id: &str,
        response: Response<'_>,
    ) -> ControlResult<bool>;
}
pub struct WithPrompts<'a, H, P> {
    pub host: &'a mut H,
    pub prompts: &'a mut PendingControls,
    pub resolver: &'a mut P,
    pub batches: Clarifications<'a>,
    pub now: f64,
}
impl<H: Handler, P: PromptResolver> WithPrompts<'_, H, P> {
    fn check(&self, a: &AuthorityConnection) -> ControlResult<()> {
        let scope = self.batches.scope;
        if scope.profile != a.profile() || scope.session != self.prompts.session() {
            return Err(denied());
        }
        self.host.owner(a, &scope.session)?;
        if !self.resolver.current(scope, self.prompts.generation()) {
            return Err(stale());
        }
        Ok(())
    }
    fn respond(&mut self, a: &AuthorityConnection, kind: &str, p: &Value) -> ControlResult {
        self.check(a)?;
        let cap = if kind == "approval" {
            "session:approve"
        } else {
            "session:respond"
        };
        a.session(p, cap)?;
        let id = text(&p["prompt_id"])?;
        if let Some((generation, deadline)) = self.prompts.restored_window(id) {
            if kind != "clarify" || p["execution_generation"] != generation {
                return Err(stale());
            }
            a.session(p, "session:submit")?;
            if !self.now.is_finite()
                || p["answer"]
                    .as_str()
                    .is_none_or(|s| s.chars().count() > 16384)
            {
                return Err(invalid());
            }
            if deadline.is_some_and(|d| self.now >= d) {
                self.prompts.settle_restored(generation, Some(id));
                return Err(stale());
            }
            // The durable ledger, not the live resolver, decides whether
            // this reply needs to be admitted as a new input.
            let result = self.host.call(a, "clarify.respond", p)?;
            if result["prompt_id"] != id
                || !matches!(
                    result["status"].as_str(),
                    Some("resolved" | "already_resolved")
                )
            {
                return Err(invalid());
            }
            self.prompts.settle_restored(generation, Some(id));
            return Ok(result);
        }
        if p["execution_generation"] != self.prompts.generation() {
            return Err(stale());
        }
        self.prompts
            .snapshot(self.now, |id| self.resolver.pending(id))?;
        self.prompts
            .respond(a, kind, p, self.now, |user, sid, g, id, answer| {
                self.resolver.resolve(user, sid, g, id, answer)
            })
    }
    fn resume(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        let mut out = self.host.call(a, "session.resume", p)?;
        self.check(a)?;
        if out["session_id"] != self.prompts.session()
            || out["execution_generation"] != self.prompts.generation()
        {
            return Err(stale());
        }
        let active = self
            .prompts
            .snapshot(self.now, |id| self.resolver.pending(id))?;
        let rows = out["prompts"].as_array_mut().ok_or_else(invalid)?;
        // Rebuild live rows from the current table. Restored questions
        // remain owned by the recovery path until that path settles them.
        let mut seen = std::collections::BTreeSet::new();
        rows.retain_mut(|row| {
            let Some(id) = row["prompt_id"].as_str().map(str::to_owned) else {
                return false;
            };
            if seen.contains(&id) || !self.prompts.restore_question(row, self.now) {
                return false;
            }
            seen.insert(id.clone());
            if let Some((_, Some(d))) = self.prompts.restored_window(&id) {
                row["deadline_at"] = Value::from(d);
                row["remaining_s"] = Value::from(d - self.now);
            }
            true
        });
        for mut row in active {
            if let Some(obj) = row.as_object_mut() {
                // These are available on the event, but not on the v1 resume card.
                obj.remove("runs_on");
                obj.remove("boundary");
                if let Some(seconds) = obj.get("timeout_s").and_then(Value::as_f64) {
                    if seconds.fract() == 0.0 && seconds < i64::MAX as f64 {
                        obj.insert("timeout_s".into(), Value::from(seconds as i64));
                    } else {
                        obj.remove("timeout_s");
                    }
                }
            }
            rows.push(row)
        }
        Ok(out)
    }
}
impl<H: Handler, P: PromptResolver> Handler for WithPrompts<'_, H, P> {
    fn approval_replay(&mut self, a: &AuthorityConnection, p: &Value, ack: bool) -> ControlResult {
        self.check(a)?;
        self.prompts
            .replay_approvals(a, p, ack, self.now, |id| self.resolver.pending(id))
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.check(a).ok().map(|_| self.batches)
    }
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
        if m == "clarify.lock" {
            self.check(a)?;
            return self.batches.lock_answer(a, p);
        }
        if p["session_id"] == self.batches.scope.session {
            match m {
                "session.resume" => return self.resume(a, p),
                "approval.respond" => return self.respond(a, "approval", p),
                "clarify.respond" => return self.respond(a, "clarify", p),
                _ => (),
            }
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

use crate::{
    approval::yolo::SessionFlags,
    gateway::{
        session_busy_controls::{
            self as busy, BusyConfig, Delivery, LatchedSteers, ReceiverState, RunningTurn,
        },
        session_contract::ExecutionState,
        session_queue_hold::{QueueHold, StopCandidates},
    },
};

pub struct TurnView {
    pub snapshot: QueueSnapshot,
    pub receiver: ReceiverState,
    pub goal_active: bool,
    pub returned_generation: Option<i64>,
}

/// Keep these callbacks on the conversation owner's ordered mutation lane.
/// The receiver rechecks the claim before delivering text or issuing Stop.
pub trait TurnOwner {
    fn view(&self, sid: &str) -> ControlResult<TurnView>;
    fn interrupt(&mut self, turn: &RunningTurn<'_>) -> ControlResult<bool>;
    fn deliver(
        &mut self,
        turn: &RunningTurn<'_>,
        verb: &str,
        content: &str,
        yield_goal: bool,
    ) -> ControlResult<Delivery>;
    fn person_joined(&mut self, turn: &RunningTurn<'_>);
    fn pause_goal(&mut self, sid: &str, interrupted_at: f64) -> ControlResult<()>;
    fn persist_flag(&mut self, route: &str, enabled: bool) -> ControlResult<()>;
    fn config_changed(&mut self, _sid: &str, _result: &Value) {}
    fn dismiss_suggestions(&mut self, _turn: &RunningTurn<'_>) -> ControlResult<bool> {
        Ok(false)
    }
    fn typed_voice_stop(&mut self, _sid: &str, _text: &str) -> ControlResult<bool> {
        Ok(false)
    }
    /// Pin unadmitted files before handing them to an asynchronous agent.
    fn retain_media(&mut self, _turn: &RunningTurn<'_>, _files: &Value) -> ControlResult<()> {
        Err(AuthorityRefusal::new("unsupported_control"))
    }
}
pub struct WithTurn<'a, H, O, R: AdmissionRepository> {
    pub host: &'a mut H,
    pub owner: &'a mut O,
    pub config: &'a mut BusyConfig,
    pub flags: &'a mut SessionFlags,
    pub hold: &'a mut QueueHold,
    pub latched: &'a mut LatchedSteers,
    pub transfers: &'a SteerTransfers,
    pub repo: &'a R,
    pub profile: &'a str,
    pub epoch: i64,
    pub now: f64,
    pub capture: Option<AttachmentCapture<'a>>,
}
impl<H: Handler, O: TurnOwner, R: AdmissionRepository> WithTurn<'_, H, O, R> {
    fn checked(&self, a: &AuthorityConnection, sid: &str) -> ControlResult<TurnView> {
        if a.profile() != self.profile || sid != self.config.session() {
            return Err(denied());
        }
        self.host.owner(a, sid)?;
        let view = self.owner.view(sid)?;
        view.snapshot.validate(a, sid, self.epoch)?;
        Ok(view)
    }
    fn interrupt(
        &mut self,
        a: &AuthorityConnection,
        p: &Value,
        sid: &str,
        before: TurnView,
    ) -> ControlResult {
        fields(
            p,
            &[
                "session_id",
                "profile",
                "execution_generation",
                "hold_queue",
            ],
        )?;
        if !p["hold_queue"].is_null() && !p["hold_queue"].is_boolean() {
            return Err(invalid());
        }
        let g = p["execution_generation"]
            .as_i64()
            .filter(|n| *n > 0)
            .ok_or_else(stale)?;
        if before.snapshot.handle.execution_generation != g as u64 {
            return Err(stale());
        }
        let turn = RunningTurn {
            sid,
            epoch: self.epoch,
            generation: g,
            managed: before.receiver == ReceiverState::Managed,
            goal_active: before.goal_active,
        };
        let queued = if p["hold_queue"] == true {
            Some(
                StopCandidates::read(self.repo, sid, self.epoch, g, self.transfers)
                    .map_err(storage)?,
            )
        } else {
            None
        };
        let stopped = self.owner.interrupt(&turn)?;
        let mut stored = true;
        if stopped {
            self.latched.discard(&turn);
            if let Some(rows) = queued {
                // The local hold survives an unavailable store. A failed
                // write must never turn a successful stop into a retry.
                stored = rows.arm(self.hold, self.repo).is_ok();
            }
        }
        let current = self.checked(a, sid)?;
        let h = &current.snapshot.handle;
        if p["hold_queue"].is_boolean()
            && ((h.execution_state == ExecutionState::Running
                && h.execution_generation == g as u64)
                || current.returned_generation == Some(g))
        {
            self.owner.pause_goal(sid, self.now)?;
        }
        let mut out = current.snapshot.handle_value();
        if !stored {
            out["hold_stored"] = Value::Bool(false)
        }
        Ok(out)
    }
    fn correct(
        &mut self,
        a: &AuthorityConnection,
        p: &Value,
        sid: &str,
        view: TurnView,
        verb: &str,
    ) -> ControlResult {
        fields(
            p,
            &[
                "session_id",
                "profile",
                "execution_generation",
                "text",
                "attachments",
            ],
        )?;
        let raw = p["text"].as_str().ok_or_else(invalid)?;
        let files = &p["attachments"];
        if !files.is_null() && (verb != "steer" || files.as_array().is_none_or(Vec::is_empty)) {
            return Err(invalid());
        }
        if files.is_null() && raw.trim().is_empty() {
            return Err(invalid());
        }
        let g = p["execution_generation"].as_i64().ok_or_else(invalid)?;
        if files.is_null() && self.owner.typed_voice_stop(sid, raw)? {
            return Ok(serde_json::json!({"voice_stopped":true}));
        }
        let h = &view.snapshot.handle;
        if h.execution_state != ExecutionState::Running
            || g < 1
            || h.execution_generation != g as u64
        {
            return Err(stale());
        }
        let turn = RunningTurn {
            sid,
            epoch: self.epoch,
            generation: g,
            managed: view.receiver == ReceiverState::Managed,
            goal_active: view.goal_active,
        };
        let content = if files.is_null() {
            raw.to_owned()
        } else {
            let c = self
                .capture
                .ok_or_else(|| AuthorityRefusal::new("unsupported_control"))?;
            if !c.staging.is_absolute()
                || !c.retained.is_absolute()
                || c.staging == c.retained
                || c.byte_limit == 0
            {
                return Err(invalid());
            }
            let data = crate::gateway::session_ingress_media::admit_attachments(
                c.retained,
                c.staging,
                files,
                c.byte_limit,
                None,
            )?;
            let committed = &data["attachments_v1"];
            let notes = busy::steer_media_text(raw, committed)?;
            self.owner.retain_media(&turn, committed)?;
            notes
        };
        // Capture may have outlived the receiving agent.
        let current = self.checked(a, sid)?;
        let latest = &current.snapshot;
        if latest.handle.execution_generation != h.execution_generation
            || latest.handle.execution_state != ExecutionState::Running
            || latest.running != view.snapshot.running
            || latest.stops != view.snapshot.stops
            || latest.handle.instance_id != h.instance_id
        {
            return Err(stale());
        }
        let turn = RunningTurn {
            managed: current.receiver == ReceiverState::Managed,
            goal_active: current.goal_active,
            ..turn
        };
        let result = busy::correct(
            a,
            &turn,
            verb,
            p,
            |_| Ok(content),
            |_, _, verb, message, yield_goal| {
                if self.owner.dismiss_suggestions(&turn)? {
                    return Ok(Delivery::Rejected);
                }
                match current.receiver {
                    ReceiverState::Building if verb == "steer" => {
                        self.latched.latch(&turn, message)
                    }
                    ReceiverState::Building | ReceiverState::Gone => Ok(Delivery::Rejected),
                    ReceiverState::Managed => Err(AuthorityRefusal::new("unsupported_control")),
                    ReceiverState::Live => self.owner.deliver(&turn, verb, message, yield_goal),
                }
            },
        )?;
        if matches!(result["status"].as_str(), Some("queued" | "redirected")) {
            self.owner.person_joined(&turn);
            self.owner.pause_goal(sid, self.now)?;
        }
        Ok(result)
    }
}
impl<H: Handler, O: TurnOwner, R: AdmissionRepository> Handler for WithTurn<'_, H, O, R> {
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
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
        // A nested queue handler owns the durable write and notification.
        // Only release this lane's in-memory fence after the same session
        // confirms success and no newer Stop has overtaken the request.
        if m == "prompt.resume_queue" && p["session_id"] == self.config.session() {
            let sid = busy::authorize(a, p, true)?;
            let before = self.checked(a, sid)?;
            let stops = self.hold.stops();
            let result = self.host.call(a, m, p)?;
            let after = self.checked(a, sid)?;
            if result["ref"]["session_id"] != sid
                || result["ref"]["profile_id"] != self.profile
                || result["authority_epoch"] != self.epoch
                || result["instance_id"] != before.snapshot.handle.instance_id
                || after.snapshot.handle.instance_id != before.snapshot.handle.instance_id
            {
                return Err(stale());
            }
            if after.snapshot.stops == before.snapshot.stops
                && self.repo.queue_hold(sid).map_err(storage)?.is_empty()
            {
                self.hold.apply_release(stops, false);
            }
            return Ok(result);
        }
        if p["session_id"] != self.config.session()
            || !matches!(
                m,
                "config.get"
                    | "config.set"
                    | "session.steer"
                    | "session.redirect"
                    | "session.interrupt"
            )
        {
            return self.host.call(a, m, p);
        }
        let sid = busy::authorize(a, p, m != "config.get")?;
        let before = self.checked(a, sid)?;
        if !self.now.is_finite() {
            return Err(invalid());
        }
        match m {
            "config.get" | "config.set" => {
                let write = m == "config.set";
                let route = self.config.route().to_owned();
                let out = self.config.busy_config(a, p, write, self.flags, |v| {
                    self.owner.persist_flag(&route, v)
                })?;
                if write {
                    self.owner.config_changed(sid, &out)
                }
                Ok(out)
            }
            "session.interrupt" => self.interrupt(a, p, sid, before),
            "session.steer" => self.correct(a, p, sid, before, "steer"),
            "session.redirect" => self.correct(a, p, sid, before, "redirect"),
            _ => Err(invalid()),
        }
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

/// Route only the branch operation through the profile's runtime repository.
/// Other mutations and the parent's event stream remain with the host.
pub struct WithBranches<'a, H> {
    pub host: &'a mut H,
    pub runtime: &'a dyn crate::persistence::authority::runtime::SessionRuntimeRepository,
    pub profile: &'a str,
    pub epoch: i64,
}
impl<H: Handler + crate::gateway::session_mutations::BranchOwner> Handler for WithBranches<'_, H> {
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if m != "session.mutate" || p["operation"] != "branch" {
            return self.host.call(a, m, p);
        }
        let sid = a.session(p, "session:control")?;
        self.host.owner(a, sid)?;
        crate::gateway::session_mutations::branch_session(
            self.runtime,
            self.epoch,
            self.profile,
            a,
            p,
            self.host,
        )
    }
}

/// Handle durable history edits while forwarding unrelated RPCs and events.
pub struct WithHistory<'a, H> {
    pub host: &'a mut H,
    pub runtime: &'a dyn crate::persistence::authority::runtime::SessionRuntimeRepository,
    pub profile: &'a str,
    pub epoch: i64,
}
impl<H: Handler + crate::gateway::session_mutations::HistoryOwner> Handler for WithHistory<'_, H> {
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if m != "session.mutate"
            || !matches!(
                p["operation"].as_str(),
                Some("rewind" | "sidebar" | "archive" | "rename")
            )
        {
            return self.host.call(a, m, p);
        }
        let sid = a.session(p, "session:control")?;
        self.host.owner(a, sid)?;
        crate::gateway::session_mutations::history_session(
            self.runtime,
            self.epoch,
            self.profile,
            a,
            p,
            self.host,
        )
    }
}

/// Opt into local session reset while retaining the host's other methods.
pub struct WithReset<'a, H, R> {
    pub host: &'a mut H,
    pub runtime: &'a R,
    pub profile: &'a str,
    pub epoch: i64,
}
impl<
        R: crate::persistence::authority::runtime::ResetRuntime,
        H: Handler + crate::gateway::session_mutations::ResetOwner,
    > Handler for WithReset<'_, H, R>
{
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if m != "session.mutate" || p["operation"] != "reset" {
            return self.host.call(a, m, p);
        }
        let sid = a.session(p, "session:control")?;
        self.host.owner(a, sid)?;
        crate::gateway::session_mutations::reset_session(
            self.runtime,
            self.epoch,
            self.profile,
            a,
            p,
            self.host,
        )
    }
}

/// Route delete retries through the durable receipt even after eviction.
pub struct WithDeletion<'a, H> {
    pub host: &'a mut H,
    pub runtime: &'a dyn crate::persistence::authority::runtime::SessionRuntimeRepository,
    pub profile: &'a str,
    pub epoch: i64,
}
impl<H: Handler + crate::gateway::session_mutations::DeleteOwner> Handler for WithDeletion<'_, H> {
    fn can_replay_delete(&self, actor: &AuthorityConnection, p: &Value) -> bool {
        if actor.profile() != self.profile || p["operation"] != "delete" {
            return false;
        }
        let Ok(sid) = actor.session(p, "session:control") else {
            return false;
        };
        let Some(request) = p["request_id"].as_str().filter(|r| !r.trim().is_empty()) else {
            return false;
        };
        self.runtime
            .has_mutation_receipt(actor.subject(), sid, request)
            .unwrap_or(false)
            && self.host.authorize_delete(actor, sid, true).is_ok()
    }
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if m != "session.mutate" || p["operation"] != "delete" {
            return self.host.call(a, m, p);
        }

        crate::gateway::session_mutations::delete_session(
            self.runtime,
            self.epoch,
            self.profile,
            a,
            p,
            self.host,
        )
    }
}

pub struct WithImports<'a, H> {
    pub host: &'a mut H,
    pub runtime: &'a dyn crate::persistence::authority::runtime::SessionRuntimeRepository,
    pub profile: &'a str,
    pub epoch: i64,
}
impl<H: Handler + crate::gateway::session_mutations::ImportOwner> Handler for WithImports<'_, H> {
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }

    fn can_replay_delete(&self, a: &AuthorityConnection, p: &Value) -> bool {
        self.host.can_replay_delete(a, p)
    }
    fn import_sessions(&mut self, a: &AuthorityConnection, p: &Value) -> Option<ControlResult> {
        Some(crate::gateway::session_mutations::import_sessions(
            self.runtime,
            self.epoch,
            self.profile,
            a,
            p,
            self.host,
        ))
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.call(a, m, p)
    }
}

pub struct WithCompression<'a, H, R> {
    pub host: &'a mut H,
    pub runtime: &'a R,
    pub profile: &'a str,
    pub epoch: i64,
}
impl<
        H: Handler + crate::gateway::session_mutations::CompressionOwner,
        R: crate::persistence::authority::runtime::CompressionRuntime,
    > Handler for WithCompression<'_, H, R>
{
    fn import_sessions(&mut self, a: &AuthorityConnection, p: &Value) -> Option<ControlResult> {
        self.host.import_sessions(a, p)
    }
    fn can_replay_delete(&self, a: &AuthorityConnection, p: &Value) -> bool {
        self.host.can_replay_delete(a, p)
    }
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if m != "session.mutate" || p["operation"] != "compress" {
            return self.host.call(a, m, p);
        }
        let sid = a.session(p, "session:control")?;
        self.host.owner(a, sid)?;
        crate::gateway::session_mutations::compress_session(
            self.runtime,
            self.epoch,
            self.profile,
            a,
            p,
            self.host,
        )
    }
}

pub struct WithPolicy<'a, H, R> {
    pub host: &'a mut H,
    pub runtime: &'a R,
    pub profile: &'a str,
    pub epoch: i64,
}
impl<
        H: Handler + crate::gateway::session_mutations::PolicyOwner,
        R: crate::persistence::authority::runtime::PolicyRuntime,
    > Handler for WithPolicy<'_, H, R>
{
    fn import_sessions(&mut self, a: &AuthorityConnection, p: &Value) -> Option<ControlResult> {
        self.host.import_sessions(a, p)
    }
    fn can_replay_delete(&self, a: &AuthorityConnection, p: &Value) -> bool {
        self.host.can_replay_delete(a, p)
    }
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if m != "session.mutate"
            || !crate::gateway::session_mutations::policy_operation(&p["operation"])
        {
            return self.host.call(a, m, p);
        }
        let sid = a.session(p, "session:control")?;
        self.host.owner(a, sid)?;
        crate::gateway::session_mutations::policy_session(
            self.runtime,
            self.epoch,
            self.profile,
            a,
            p,
            self.host,
        )
    }
}

/// Hosts using this adapter also call apply_pending before claiming the next turn.
pub struct WithDeferredPolicy<'a, H, R> {
    pub host: &'a mut H,
    pub runtime: &'a R,
    pub profile: &'a str,
    pub epoch: i64,
}
impl<
        H: Handler + crate::gateway::session_mutations::PolicyOwner,
        R: crate::persistence::authority::runtime::DeferredRuntime,
    > Handler for WithDeferredPolicy<'_, H, R>
{
    fn import_sessions(&mut self, a: &AuthorityConnection, p: &Value) -> Option<ControlResult> {
        self.host.import_sessions(a, p)
    }
    fn can_replay_delete(&self, a: &AuthorityConnection, p: &Value) -> bool {
        self.host.can_replay_delete(a, p)
    }
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if m != "session.mutate"
            || !crate::gateway::session_mutations::policy_operation(&p["operation"])
        {
            return self.host.call(a, m, p);
        }
        let sid = a.session(p, "session:control")?;
        self.host.owner(a, sid)?;
        crate::gateway::session_deferred_pick::policy_or_defer(
            self.runtime,
            self.epoch,
            self.profile,
            a,
            p,
            self.host,
        )
    }
}

pub struct WithRefresh<'a, H, R> {
    pub host: &'a mut H,
    pub runtime: &'a R,
    pub profile: &'a str,
    pub refreshes: &'a mut crate::gateway::session_policy_refresh::Refreshes,
    pub epoch: i64,
}
impl<
        H: Handler + crate::gateway::session_ancillary::ReloadOwner,
        R: crate::persistence::authority::runtime::RefreshRuntime,
    > Handler for WithRefresh<'_, H, R>
{
    fn import_sessions(&mut self, a: &AuthorityConnection, p: &Value) -> Option<ControlResult> {
        self.host.import_sessions(a, p)
    }
    fn can_replay_delete(&self, a: &AuthorityConnection, p: &Value) -> bool {
        self.host.can_replay_delete(a, p)
    }
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
    fn reload_mcp(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        crate::gateway::session_policy_refresh::RefreshSession {
            store: self.runtime,
            epoch: self.epoch,
            profile: self.profile,
            actor: a,
            host: self.host,
            refreshes: self.refreshes,
        }
        .reload_mcp(p)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if m == "session.resume" {
            a.authorize("session:read", p)?;
            if a.profile() != self.profile {
                return Err(denied());
            }
            if let Some(sid) = p["session_id"].as_str().filter(|s| !s.is_empty()) {
                self.host.owner(a, sid)?;
                let attached = a.session(p, "session:read").is_ok();
                crate::gateway::session_policy_refresh::RefreshSession {
                    store: self.runtime,
                    epoch: self.epoch,
                    profile: self.profile,
                    actor: a,
                    host: self.host,
                    refreshes: self.refreshes,
                }
                .resume(sid, attached);
            }
        }
        self.host.call(a, m, p)
    }
}

impl<
        H: crate::terminal_backends::process_registry::ProcessHost,
        D: crate::gateway::session_ancillary::JobOwner,
    > Handler for crate::gateway::session_ancillary::SessionJobs<'_, H, D>
{
    fn owns(&self, a: &AuthorityConnection, sid: &str) -> bool {
        a.profile() == self.profile && a.subject() == self.subject && sid == self.session
    }
    fn session_job(&mut self, a: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        self.dispatch(a, method, p)
    }
}
