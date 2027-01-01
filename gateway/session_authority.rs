//! Single-owner session scheduler. The repository owns durable transitions. The
//! authenticated host owns live adapters, model execution and viewer delivery.
use super::{
    session_claim_return::{return_unstamped, LiveClaim},
    session_contract::{
        self as api, AdmissionReceipt, AuthorityRefusal, JsonObject, SessionActor, SessionHandle,
        SessionRef, SessionResult, Submission,
    },
    session_controls::{denied, fields, invalid},
    session_events::SessionEvents,
    session_execution::{Turn, TurnResult},
    session_queue_batch::{claim_ready, unknown_group, BatchPolicy},
    session_queue_hold::{next_queued, QueueHold},
    session_settlement_recovery::{self as recovery, RecoveryState},
};
use crate::persistence::{
    authority::{
        admissions::{
            self as db, AdmissionGate, AdmissionRecord, AdmissionRepository,
            AdmissionStatus as Status, Settle, Settlement,
        },
        bindings::SessionBindingRepository,
        vocabulary::OwnerRule,
    },
    core::{errors::PersistenceError, fences::AuthorityEpoch},
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    time::Duration,
};
fn stale() -> AuthorityRefusal {
    AuthorityRefusal::new("stale_generation")
}
fn missing() -> AuthorityRefusal {
    AuthorityRefusal::new("not_found")
}
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn refusal(e: PersistenceError) -> AuthorityRefusal {
    match e {
        PersistenceError::AuthorityRefusal(v) => v,
        e => AuthorityRefusal::new(e.refusal_reason().unwrap_or("storage_unavailable")),
    }
}
pub fn admission_row(r: &AdmissionRecord) -> Value {
    json!({"seq":r.seq,"admission_id":r.admission_id,"request_id":r.request_id,"principal_id":r.principal_id,
        "target_session_id":r.target_session_id,"payload":r.payload,"intent":r.intent.as_str(),
        "status":r.status.as_str(),"outcome":r.outcome,"owner_epoch":r.owner_epoch,"generation":r.generation,"started_at":r.started_at})
}
pub fn create_local(
    bindings: &impl SessionBindingRepository,
    epoch: AuthorityEpoch,
    actor: &SessionActor,
    request: &api::SessionCreate,
    policy: JsonObject,
    rule: Option<&OwnerRule>,
    profile_name: Option<&str>,
) -> SessionResult<SessionRef> {
    let local = super::session_local::Actor {
        profile: actor.profile_id.clone(),
        subject: actor.subject.clone(),
        transport: actor.transport_id.clone(),
        capabilities: actor.capabilities.iter().cloned().collect(),
    };
    let now = crate::cron::jobs_time::utc_iso(crate::cron::jobs_time::now_epoch());
    let staged = super::session_local::stage_local_session(
        &local,
        &actor.profile_id,
        &request.request_id,
        &now,
        policy,
        |sid| {
            crate::session_rules::route_entries::build_session_key(
                &json!({"platform":"local","chat_type":"dm","chat_id":sid.0}),
                false,
                false,
                profile_name,
            )
            .unwrap_or_default()
        },
    )
    .map_err(AuthorityRefusal::new)?;
    let result = super::session_local::commit_local_session(bindings, epoch, &staged, rule, None)
        .map_err(refusal)?;
    Ok(SessionRef {
        profile_id: result.binding.profile_id,
        session_id: result.binding.session_id.0,
    })
}
pub trait AuthorityHost {
    type Policy: BatchPolicy;
    /// Must enforce ownership and restore the durable binding if needed.
    fn authorize(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        capability: &str,
    ) -> SessionResult<()>;
    fn create(
        &self,
        actor: &SessionActor,
        request: api::SessionCreate,
    ) -> SessionResult<SessionRef>;
    fn revision(&self, target: &SessionRef) -> SessionResult<(u64, u64)>;
    fn policy(&self, target: &SessionRef) -> SessionResult<Self::Policy>;
    /// Local owners with deferred policy support call session_deferred_pick::apply_pending
    /// here using their authorized connection. Return true to rebuild the batch policy.
    fn before_local_claim(
        &self,
        _target: &SessionRef,
        _epoch: i64,
        _reask: bool,
    ) -> SessionResult<bool> {
        Ok(false)
    }
    fn gate(&self) -> AdmissionGate<'_>;
    fn execute(&self, turn: &Turn<'_>) -> TurnResult;
    fn filter(&self, value: &str) -> String;
    fn wait(&self, _delay: Duration) -> bool {
        false
    }
    fn wake(&self, _target: &SessionRef) {}
    fn fanout(&self, _target: &SessionRef, _frame: Value) {}
    fn native_owner(&self, _actor: &SessionActor) -> bool {
        false
    }
    fn submission_source(&self, _target: &SessionRef) -> SessionResult<Value> {
        Err(denied())
    }
    fn deliver_replay(
        &self,
        _actor: &SessionActor,
        _subscription: &str,
        frames: Vec<Value>,
    ) -> SessionResult<()> {
        if frames.is_empty() {
            Ok(())
        } else {
            Err(AuthorityRefusal::new("snapshot_required"))
        }
    }
    fn attachment_capture(
        &self,
        _actor: &SessionActor,
        _target: &SessionRef,
        _attachments: &Value,
        _prior: Option<&AdmissionRecord>,
    ) -> SessionResult<Value> {
        Err(denied())
    }
    fn history(
        &self,
        _actor: &SessionActor,
        _target: &SessionRef,
    ) -> SessionResult<Vec<JsonObject>> {
        Err(denied())
    }
    fn prompts(
        &self,
        _actor: &SessionActor,
        _target: &SessionRef,
    ) -> SessionResult<Vec<JsonObject>> {
        Ok(vec![])
    }
    fn interrupt(&self, _target: &SessionRef, _generation: u64) -> SessionResult<()> {
        Err(denied())
    }
    fn respond(
        &self,
        _actor: &SessionActor,
        _target: &SessionRef,
        _generation: u64,
        _id: &str,
        _response: JsonObject,
    ) -> SessionResult<JsonObject> {
        Err(denied())
    }
    fn mutate(
        &self,
        _actor: &SessionActor,
        _target: &SessionRef,
        _revision: u64,
        _request: &str,
        _action: &str,
        _args: JsonObject,
    ) -> SessionResult<()> {
        Err(denied())
    }
    fn detached(
        &self,
        _target: &SessionRef,
        _last: bool,
        _reason: Option<&str>,
        _reset: Option<&str>,
    ) -> SessionResult<()> {
        Ok(())
    }
}
struct LiveSession {
    viewer_attached: bool,
    stream: SessionEvents,
    claim: LiveClaim,
    hold: QueueHold,
}
pub struct SessionAuthority<'a, R, H> {
    repo: &'a R,
    host: &'a H,
    profile: String,
    instance: String,
    epoch: i64,
    live: RefCell<HashMap<String, LiveSession>>,
    scheduled: RefCell<VecDeque<String>>,
    viewers: RefCell<HashMap<String, (SessionActor, SessionRef)>>,
    serial: Cell<u64>,
}
impl<'a, R: AdmissionRepository, H: AuthorityHost> SessionAuthority<'a, R, H> {
    pub fn new(
        repo: &'a R,
        host: &'a H,
        profile: &str,
        instance: &str,
        epoch: i64,
    ) -> SessionResult<Self> {
        if profile.is_empty() || instance.is_empty() || epoch < 1 {
            return Err(invalid());
        }
        Ok(Self {
            repo,
            host,
            profile: profile.into(),
            instance: instance.into(),
            epoch,
            live: RefCell::default(),
            scheduled: RefCell::default(),
            viewers: RefCell::default(),
            serial: Cell::new(0),
        })
    }
    fn target(&self, sid: &str) -> SessionRef {
        SessionRef {
            profile_id: self.profile.clone(),
            session_id: sid.into(),
        }
    }
    fn register(&self, target: &SessionRef) -> SessionResult<()> {
        if target.profile_id != self.profile || target.session_id.is_empty() {
            return Err(denied());
        }
        let sid = &target.session_id;
        if self.live.borrow().contains_key(sid) {
            return Ok(());
        }
        let mut hold = QueueHold::default();
        hold.restore(self.repo, sid).map_err(refusal)?;
        let stream = SessionEvents::new(&format!("{}:{}:{}", self.instance, self.epoch, sid))
            .map_err(|_| storage())?;
        self.live.borrow_mut().insert(
            sid.clone(),
            LiveSession {
                viewer_attached: false,
                stream,
                hold,
                claim: LiveClaim {
                    session_id: sid.clone(),
                    ..Default::default()
                },
            },
        );
        Ok(())
    }
    fn authorize(&self, actor: &SessionActor, target: &SessionRef, cap: &str) -> SessionResult<()> {
        actor.require(target, cap)?;
        if target.profile_id != self.profile {
            return Err(AuthorityRefusal::new("profile_mismatch"));
        }
        self.host.authorize(actor, target, cap)?;
        self.register(target)
    }
    fn pending(&self, target: &SessionRef) -> SessionResult<Vec<AdmissionRecord>> {
        self.repo.list(&target.session_id, true).map_err(refusal)
    }
    fn handle(
        &self,
        target: &SessionRef,
        rows: &[AdmissionRecord],
    ) -> SessionResult<SessionHandle> {
        let (revision, generation) = self.host.revision(target)?;
        let active = rows
            .iter()
            .find(|r| r.status == Status::Unknown)
            .or_else(|| rows.iter().find(|r| r.status == Status::Started));
        let execution_state = match active.map(|r| r.status) {
            Some(Status::Unknown) => api::ExecutionState::Unknown,
            Some(Status::Started) => api::ExecutionState::Running,
            _ => api::ExecutionState::Idle,
        };
        Ok(SessionHandle {
            session_ref: target.clone(),
            instance_id: self.instance.clone(),
            authority_epoch: self.epoch as u64,
            revision,
            execution_generation: active
                .and_then(|r| r.generation)
                .and_then(|n| u64::try_from(n).ok())
                .unwrap_or(generation),
            execution_state,
        })
    }
    fn receipt_for(&self, row: &AdmissionRecord) -> SessionResult<AdmissionReceipt> {
        let status = match row.status {
            Status::Queued => api::AdmissionStatus::Queued,
            Status::Started => api::AdmissionStatus::Started,
            Status::Unknown => api::AdmissionStatus::Unknown,
            Status::Terminal => api::AdmissionStatus::Terminal,
        };
        Ok(AdmissionReceipt {
            admission_id: row.admission_id.clone(),
            session_ref: self.target(&row.target_session_id),
            sequence: row.seq.try_into().map_err(|_| storage())?,
            status,
            outcome: row.outcome.clone(),
            authority_epoch: row
                .owner_epoch
                .unwrap_or(self.epoch)
                .try_into()
                .map_err(|_| storage())?,
            execution_generation: row
                .generation
                .map(u64::try_from)
                .transpose()
                .map_err(|_| storage())?,
        })
    }
    fn owned(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        id: &str,
    ) -> SessionResult<AdmissionRecord> {
        self.authorize(actor, target, "session:submit")?;
        let row = self
            .repo
            .get(id)
            .map_err(refusal)?
            .filter(|r| r.target_session_id == target.session_id)
            .ok_or_else(missing)?;
        if row.principal_id != actor.subject && !actor.capabilities.contains("session:control") {
            return Err(denied());
        }
        Ok(row)
    }
    pub fn schedule(&self, target: &SessionRef) -> SessionResult<bool> {
        self.register(target)?;
        let rows = self.pending(target)?;
        if rows
            .iter()
            .any(|r| matches!(r.status, Status::Started | Status::Unknown))
        {
            return Ok(false);
        }
        let Some(head) = next_queued(&rows) else {
            return Ok(false);
        };
        let sid = &target.session_id;
        {
            let mut sessions = self.live.borrow_mut();
            let live = sessions.get_mut(sid).ok_or_else(missing)?;
            if live.claim.executing.is_some()
                || live
                    .hold
                    .drain_holds_head(self.repo, sid, Some(head))
                    .map_err(refusal)?
            {
                return Ok(false);
            }
        }
        if self.scheduled.borrow().contains(sid) {
            return Ok(false);
        }
        self.scheduled.borrow_mut().push_back(sid.clone());
        self.host.wake(target);
        Ok(true)
    }
    pub fn recover(&self) -> SessionResult<HashMap<String, SessionResult<bool>>> {
        db::raise_gate(self.host.gate())?;
        self.repo.recover(self.epoch).map_err(refusal)?;
        let statuses = ["queued", "unknown", "started"]
            .into_iter()
            .map(String::from)
            .collect();
        let mut ids: Vec<_> = self
            .repo
            .pending_targets(&statuses, None)
            .map_err(refusal)?
            .into_iter()
            .collect();
        ids.sort();
        let mut results = HashMap::new();
        for sid in ids {
            let target = self.target(&sid);
            let result = (|| {
                let rows = self.pending(&target)?;
                if rows.iter().any(|r| r.status == Status::Unknown) {
                    return Err(AuthorityRefusal::new("unknown_execution"));
                }
                let policy = self.host.policy(&target)?;
                if rows
                    .iter()
                    .any(|r| r.payload.contains_key("native_text_v1") || !policy.validate(r))
                {
                    return Err(denied());
                }
                self.schedule(&target)
            })();
            results.insert(sid, result);
        }
        Ok(results)
    }
    pub fn recover_native_sessions<N: super::session_envelope::NativeHost>(
        &self,
        native: &N,
        bindings: &[(String, Value, String)],
    ) -> HashMap<String, SessionResult<bool>> {
        let mut result = HashMap::new();
        for (sid, source, adapter) in bindings {
            let target = self.target(sid);
            let recover = || {
                if bindings.iter().filter(|b| b.0 == *sid).count() != 1 {
                    return Err(AuthorityRefusal::new("admission_conflict"));
                }
                let latest = self
                    .repo
                    .latest_admission(sid, "native_text_v1", None)
                    .map_err(refusal)?
                    .ok_or_else(missing)?;
                let check = |r: &AdmissionRecord| {
                    super::session_envelope::check_native_route(
                        native,
                        &Value::Object(r.payload.clone()),
                        sid,
                        source,
                        adapter,
                    )
                };
                let (_, route) = check(&latest)?;
                let policy = self.host.policy(&target)?;
                for row in self.pending(&target)? {
                    if row.status == Status::Unknown {
                        return Err(AuthorityRefusal::new("unknown_execution"));
                    }
                    if row.status == Status::Queued
                        && (!policy.validate(&row)
                            || row.payload.contains_key("native_text_v1")
                                && check(&row)?.1 != route)
                    {
                        return Err(denied());
                    }
                }
                self.schedule(&target)
            };
            result.insert(sid.clone(), recover());
        }
        result
    }
    pub fn admit_native<N: super::session_envelope::NativeHost>(
        &self,
        lane: &super::session_ingress::NativeLane<'_, R, N>,
        event: &Value,
        request: &str,
        raw: Option<&Value>,
    ) -> SessionResult<AdmissionReceipt> {
        self.authorize(lane.actor, lane.target, "session:submit")?;
        if self.epoch != lane.epoch || !std::ptr::eq(self.repo, lane.repo) {
            return Err(stale());
        }
        db::raise_gate(self.host.gate())?;
        let (row, _) = lane.admit_message(event, request, raw).map_err(refusal)?;
        if row.status == Status::Queued {
            self.schedule(lane.target)?;
        }
        self.receipt_for(&row)
    }
    pub fn resolve_unknown(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        id: &str,
        generation: i64,
    ) -> SessionResult<AdmissionReceipt> {
        self.authorize(actor, target, "session:control")?;
        let row = self.owned(actor, target, id)?;
        if row.status != Status::Unknown || row.generation != Some(generation) {
            return Err(stale());
        }
        let group =
            unknown_group(self.repo, &target.session_id, id, generation).map_err(refusal)?;
        let first = group.first().ok_or_else(stale)?;
        self.repo
            .resolve_unknown(
                self.epoch,
                &first.admission_id,
                generation,
                None,
                None,
                false,
            )
            .map_err(refusal)?;
        self.schedule(target)?;
        self.receipt_for(&self.owned(actor, target, id)?)
    }
    pub fn resume_queue(&self, actor: &SessionActor, target: &SessionRef) -> SessionResult<bool> {
        self.authorize(actor, target, "session:control")?;
        let resumed = {
            let mut live = self.live.borrow_mut();
            let hold = &mut live.get_mut(&target.session_id).ok_or_else(missing)?.hold;
            hold.resume_queue(self.repo, self.epoch, actor, target, hold.stops())
                .map_err(refusal)?
        };
        self.schedule(target)?;
        Ok(resumed)
    }
    /// Called by the owner loop, one turn per lane per visit. The worker is never
    /// retried here. Only the already-computed result can be retried.
    pub fn run_next(&self) -> SessionResult<Option<AdmissionReceipt>> {
        db::raise_gate(self.host.gate())?;
        let Some(sid) = self.scheduled.borrow_mut().pop_front() else {
            return Ok(None);
        };
        let target = self.target(&sid);
        let mut policy = self.host.policy(&target)?;
        let pending = self.pending(&target)?;
        if pending.iter().any(|r| r.status == Status::Unknown) {
            return Err(AuthorityRefusal::new("unknown_execution"));
        }
        if pending.iter().any(|r| r.status == Status::Started) {
            return Ok(None);
        }
        if policy.local() {
            let Some(head) = next_queued(&pending) else {
                return Ok(None);
            };
            let reask = {
                let mut sessions = self.live.borrow_mut();
                let live = sessions.get_mut(&sid).ok_or_else(missing)?;
                if live.claim.executing.is_some()
                    || live
                        .hold
                        .drain_holds_head(self.repo, &sid, Some(head))
                        .map_err(refusal)?
                {
                    return Ok(None);
                }
                std::mem::take(&mut live.viewer_attached)
            };
            // Publishing a selection can schedule more work. Release the live
            // borrow before entering the host and check the gate again after.
            match self.host.before_local_claim(&target, self.epoch, reask) {
                Ok(true) => policy = self.host.policy(&target)?,
                Ok(false) => {}
                Err(e) => {
                    self.live
                        .borrow_mut()
                        .get_mut(&sid)
                        .ok_or_else(missing)?
                        .viewer_attached |= reask;
                    return Err(e);
                }
            }
            db::raise_gate(self.host.gate())?;
        }
        let (claim, compiled) = {
            let mut sessions = self.live.borrow_mut();
            let live = sessions.get_mut(&sid).ok_or_else(missing)?;
            if live.claim.executing.is_some() {
                return Ok(None);
            }
            let Some(pair) = claim_ready(
                self.repo,
                self.epoch,
                &mut live.claim,
                &mut live.hold,
                &policy,
                self.host.gate(),
            )
            .map_err(refusal)?
            else {
                return Ok(None);
            };
            pair
        };
        let row = &claim.record;
        let generation = row.generation.filter(|n| *n > 0).ok_or_else(stale)?;
        let valid = row.owner_epoch == Some(self.epoch)
            && row.target_session_id == sid
            && row.status == Status::Started
            && std::iter::once(&*claim).chain(&claim.batch).all(|part| {
                part.record.generation == Some(generation)
                    && part.record.target_session_id == sid
                    && part.record.owner_epoch == Some(self.epoch)
                    && policy.validate(&part.record)
            });
        let outcome = if !valid || db::raise_gate(self.host.gate()).is_err() {
            TurnResult::NotStarted
        } else {
            {
                let mut sessions = self.live.borrow_mut();
                let live = sessions.get_mut(&sid).ok_or_else(missing)?;
                live.claim.executing = Some(generation);
                live.stream.set_turn(generation as u64, &row.admission_id);
            }
            let task = Turn {
                row,
                compiled: &compiled,
                epoch: self.epoch,
                generation,
            };
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                task.execute(|turn| self.host.execute(turn))
            }))
            .unwrap_or(TurnResult::Unknown)
        };
        self.live
            .borrow_mut()
            .get_mut(&sid)
            .ok_or_else(missing)?
            .claim
            .executing = None;
        let mut frames = vec![];
        let mut state = RecoveryState::default();
        let result = (|| -> SessionResult<AdmissionRecord> {
            match outcome {
                TurnResult::NotStarted => {
                    let mut sessions = self.live.borrow_mut();
                    let live = sessions.get_mut(&sid).ok_or_else(missing)?;
                    if !return_unstamped(self.repo, &mut live.claim, &claim, self.epoch)
                        .map_err(refusal)?
                    {
                        return Err(stale());
                    }
                    self.repo
                        .get(&row.admission_id)
                        .map_err(refusal)?
                        .ok_or_else(missing)
                }
                TurnResult::Unknown => Err(AuthorityRefusal::new("unknown_execution")),
                TurnResult::Finished {
                    outcome,
                    response,
                    result,
                } => {
                    let (outcome, result) = super::session_results::prepare_result(
                        row,
                        &response,
                        outcome,
                        result,
                        &|s| self.host.filter(s),
                    )
                    .map_err(refusal)?;
                    let captured = Value::Object(result.clone());
                    let execution =
                        json!({"execution_generation":generation,"authority_epoch":self.epoch});
                    let label = match outcome {
                        Settlement::Completed => "completed",
                        Settlement::Interrupted => "interrupted",
                        Settlement::Rejected => "rejected",
                        Settlement::Failed => "failed",
                    };
                    let turn = recovery::Turn {
                        row,
                        epoch: self.epoch,
                        response: captured["result"]["final_response"].as_str(),
                        captured: &captured,
                        outcome: label,
                        execution: &execution,
                    };
                    let mut sessions = self.live.borrow_mut();
                    let live = sessions.get_mut(&sid).ok_or_else(missing)?;
                    recovery::settle_with_retry(
                        self.repo,
                        &mut state,
                        &turn,
                        &mut live.stream,
                        || Settle {
                            outcome: match label {
                                "completed" => Settlement::Completed,
                                "interrupted" => Settlement::Interrupted,
                                "rejected" => Settlement::Rejected,
                                _ => Settlement::Failed,
                            },
                            result: Some(result.clone()),
                            transfers: None,
                            boundary: None,
                        },
                        |delay| self.host.wait(delay),
                        |frame| frames.push(frame),
                    )
                    .map_err(refusal)
                }
            }
        })();
        for frame in frames {
            self.host.fanout(&target, frame)
        }
        let settled = match result {
            Ok(record) => record,
            Err(_) if state.committed().is_some() => {
                state.committed().cloned().ok_or_else(storage)?
            }
            Err(err) => {
                if self
                    .repo
                    .get(&row.admission_id)
                    .map_err(refusal)?
                    .is_some_and(|r| {
                        r.status == Status::Started
                            && r.owner_epoch == Some(self.epoch)
                            && r.generation == Some(generation)
                    })
                {
                    recovery::recover_failed_settlement(
                        self.repo,
                        row,
                        self.epoch,
                        || None,
                        |delay| self.host.wait(delay),
                    )
                    .map_err(refusal)?;
                }
                return Err(err);
            }
        };
        if settled.status == Status::Terminal {
            self.schedule(&target)?;
        }
        Ok(Some(self.receipt_for(&settled)?))
    }
    pub fn replay(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        epoch: &str,
        seq: u64,
    ) -> SessionResult<Value> {
        self.authorize(actor, target, "session:read")?;
        Ok(self
            .live
            .borrow()
            .get(&target.session_id)
            .ok_or_else(missing)?
            .stream
            .since(epoch, seq, Some(3 * 1024 * 1024)))
    }
    fn running(&self, target: &SessionRef, generation: u64) -> SessionResult<()> {
        if self.pending(target)?.iter().any(|r| {
            r.status == Status::Started
                && r.owner_epoch == Some(self.epoch)
                && r.generation
                    .is_some_and(|g| g > 0 && g as u64 == generation)
        }) {
            Ok(())
        } else {
            Err(stale())
        }
    }
}
impl<R: AdmissionRepository, H: AuthorityHost> api::SessionAuthority
    for SessionAuthority<'_, R, H>
{
    async fn create(
        &self,
        actor: &SessionActor,
        request: api::SessionCreate,
    ) -> SessionResult<SessionHandle> {
        if actor.profile_id != self.profile
            || actor.subject.trim().is_empty()
            || actor.transport_id.is_empty()
            || !actor.capabilities.contains("session:create")
        {
            return Err(denied());
        }
        if request.request_id.trim().is_empty() {
            return Err(invalid());
        }
        db::raise_gate(self.host.gate())?;
        let target = self.host.create(actor, request)?;
        self.register(&target)?;
        self.handle(&target, &self.pending(&target)?)
    }
    async fn resolve(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
    ) -> SessionResult<SessionHandle> {
        self.authorize(actor, target, "session:read")?;
        self.handle(target, &self.pending(target)?)
    }
    async fn attach(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        history: bool,
        replay_from: Option<(&str, u64)>,
    ) -> SessionResult<api::SubscriptionSnapshot> {
        self.authorize(actor, target, "session:read")?;
        let rows = self.pending(target)?;
        let handle = self.handle(target, &rows)?;
        let mut pending = vec![];
        for row in &rows {
            let visible =
                row.principal_id == actor.subject || actor.capabilities.contains("session:control");
            let text = if visible {
                row.payload
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            } else {
                ""
            };
            pending.push(api::PendingAdmission {
                receipt: self.receipt_for(row)?,
                input_id: row.admission_id.clone(),
                text: text.into(),
                controls: if visible
                    && row.status == Status::Queued
                    && actor.capabilities.contains("session:submit")
                {
                    vec!["cancel".into()]
                } else {
                    vec![]
                },
                steering: row.intent == db::AdmissionIntent::Steer,
                client: None,
                automation: row.payload.contains_key("local_automation_v1"),
                display_kind: None,
                detached_hold: None,
            })
        }
        let prompts = self.host.prompts(actor, target)?;
        let snapshot = history;
        let history = if history {
            self.host.history(actor, target)?
        } else {
            vec![]
        };
        let (epoch, last_sequence, replay) = {
            let sessions = self.live.borrow();
            let stream = &sessions.get(&target.session_id).ok_or_else(missing)?.stream;
            let (e, s) = stream.watermark();
            (
                e.to_owned(),
                s,
                replay_from.and_then(|(epoch, seq)| stream.catch_up(epoch, seq)),
            )
        };
        if replay_from.is_some() && replay.is_none() && !snapshot {
            return Err(AuthorityRefusal::new("snapshot_required"));
        }
        let serial = self.serial.get().checked_add(1).ok_or_else(storage)?;
        self.serial.set(serial);
        let id = format!("{}:{}:{serial}", self.instance, self.epoch);
        if let Some(frames) = replay {
            self.host.deliver_replay(actor, &id, frames)?;
        }
        self.live
            .borrow_mut()
            .get_mut(&target.session_id)
            .ok_or_else(missing)?
            .viewer_attached = true;
        self.viewers
            .borrow_mut()
            .insert(id.clone(), (actor.clone(), target.clone()));
        Ok(api::SubscriptionSnapshot {
            subscription_id: id,
            handle,
            replay_epoch: epoch,
            last_sequence,
            history,
            pending,
            prompts,
            transcript_target: Some(target.session_id.clone()),
            turn_started_at: rows
                .iter()
                .find(|r| r.status == Status::Started)
                .and_then(|r| r.started_at),
        })
    }
    async fn detach(
        &self,
        actor: &SessionActor,
        id: &str,
        reason: Option<&str>,
        reset: Option<&str>,
    ) -> SessionResult<()> {
        let (viewer, target) = self.viewers.borrow().get(id).cloned().ok_or_else(missing)?;
        if &viewer != actor {
            return Err(denied());
        }
        self.authorize(
            actor,
            &target,
            if reset.is_some() || reason.is_some() {
                "session:control"
            } else {
                "session:read"
            },
        )?;
        let last = !self
            .viewers
            .borrow()
            .iter()
            .any(|(key, (_, t))| key != id && *t == target);
        self.host.detached(&target, last, reason, reset)?;
        self.viewers.borrow_mut().remove(id);
        Ok(())
    }
    async fn submit(
        &self,
        actor: &SessionActor,
        request: Submission,
    ) -> SessionResult<AdmissionReceipt> {
        let target = &request.session_ref;
        self.authorize(actor, target, "session:submit")?;
        db::raise_gate(self.host.gate())?;
        if request.request_id.trim().is_empty()
            || request.intent != api::Intent::Queue
            || request.interrupt_admission_id.is_some()
        {
            return Err(invalid());
        }
        let p = Value::Object(request.payload);
        fields(
            &p,
            &[
                "text",
                "attachments",
                "finite",
                "unattended",
                "amateras_launched",
                "surface",
                "voice_context",
                "interrupted",
                "voice_turn",
                "voice_aside",
                "hud_origin",
                "display_kind",
                "title_preview",
                "reply_to",
                "turn_author",
                "api_text",
                "goal_resume",
                "model_override",
                "clarify_batch",
                "observe_computer",
                "client",
            ],
        )?;
        let mut payload = JsonObject::new();
        payload.insert(
            "text".into(),
            json!(p["text"].as_str().ok_or_else(invalid)?),
        );
        let mut finite = p.clone();
        if let Some(flag) = p.get("amateras_launched") {
            finite["hermes_launched"] = flag.clone()
        }
        let source = self.host.submission_source(target)?;
        let user = source["user_id"].as_str();
        if source["platform"] == "bot_room" || source["guard_required"] == true {
            return Err(denied());
        }
        if user != Some(actor.subject.as_str()) {
            if !actor.capabilities.contains("session:operator") {
                return Err(denied());
            }
            payload.insert("local_operator_v1".into(),json!({"profile_id":self.profile,"session_id":target.session_id,"principal_id":actor.subject}));
        }
        let submitter = super::session_finite::Submitter {
            native_owner: self.host.native_owner(actor),
            user_id: user,
            subject: &actor.subject,
            platform: source["platform"].as_str().ok_or_else(denied)?,
        };
        for part in [
            super::session_finite::admit_finite(&finite, Some(&submitter))?,
            super::session_surface::admit_surface(&p)?,
            super::session_display::admit_display(&p).map_err(AuthorityRefusal::new)?,
            super::session_cli_turn::admit_cli_turn(&p)?,
        ] {
            payload.extend(part.as_object().ok_or_else(invalid)?.clone());
        }
        if !p["attachments"].is_null() {
            let prior = self
                .repo
                .find(&actor.subject, &target.session_id, &request.request_id)
                .map_err(refusal)?;
            let data =
                self.host
                    .attachment_capture(actor, target, &p["attachments"], prior.as_ref())?;
            payload.insert(
                "attachments_v1".into(),
                data.get("attachments_v1")
                    .filter(|v| v.is_object())
                    .ok_or_else(invalid)?
                    .clone(),
            );
        }
        let (row, _) = self
            .repo
            .admit(db::Admit {
                epoch: self.epoch,
                principal_id: &actor.subject,
                session_id: &target.session_id,
                request_id: &request.request_id,
                payload: &payload,
                intent: db::AdmissionIntent::Queue,
                gate: self.host.gate(),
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
            .map_err(refusal)?;
        if row.status == Status::Queued {
            self.schedule(target)?;
        }
        self.receipt_for(&row)
    }
    async fn receipt(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        id: &str,
    ) -> SessionResult<AdmissionReceipt> {
        self.receipt_for(&self.owned(actor, target, id)?)
    }
    async fn cancel_queued(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        id: &str,
    ) -> SessionResult<AdmissionReceipt> {
        let row = self.owned(actor, target, id)?;
        if row.status != Status::Queued {
            return Err(stale());
        }
        let cancelled = self.repo.cancel(self.epoch, id).map_err(refusal)?;
        self.schedule(target)?;
        self.receipt_for(&cancelled)
    }
    async fn interrupt(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        generation: u64,
    ) -> SessionResult<SessionHandle> {
        self.authorize(actor, target, "session:control")?;
        self.running(target, generation)?;
        self.host.interrupt(target, generation)?;
        self.handle(target, &self.pending(target)?)
    }
    async fn respond(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        generation: u64,
        id: &str,
        response: JsonObject,
    ) -> SessionResult<JsonObject> {
        self.authorize(actor, target, "session:approve")?;
        self.running(target, generation)?;
        if id.is_empty()
            || !self
                .host
                .prompts(actor, target)?
                .iter()
                .any(|p| p.get("prompt_id").and_then(Value::as_str) == Some(id))
        {
            return Err(stale());
        }
        self.host.respond(actor, target, generation, id, response)
    }
    async fn mutate(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        revision: u64,
        request_id: &str,
        action: &str,
        args: JsonObject,
    ) -> SessionResult<SessionHandle> {
        self.authorize(actor, target, "session:control")?;
        if request_id.is_empty() || action.is_empty() {
            return Err(invalid());
        }
        if self.host.revision(target)?.0 != revision {
            return Err(AuthorityRefusal::new("stale_revision"));
        }
        self.host
            .mutate(actor, target, revision, request_id, action, args)?;
        self.handle(target, &self.pending(target)?)
    }
}
