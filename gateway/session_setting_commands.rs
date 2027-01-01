//! Settings changes are committed under the session revision and generation.
use super::{
    session_controls::AuthorityConnection,
    session_deferred_pick::defer_pick,
    session_mutation_policy::prepare_reasoning,
    session_mutations::{mutate_session, Control},
    session_policy::decode,
};
use crate::persistence::{
    authority::runtime::{DeferredPick, PickOperation, SessionRuntimeRepository},
    core::errors::{AuthorityRefusal, PersistenceError},
    sqlite::conversation::_store::sessions::get_session,
};
use rusqlite::Connection;
use serde_json::{json, Value};

pub fn local_live_for_route<'a>(sessions: &'a [Value], route: &str) -> Option<&'a Value> {
    if route.is_empty() {
        return None;
    }
    sessions
        .iter()
        .find(|v| v["source"]["platform"] == "local" && v["route"] == route)
}
pub fn local_live<'a>(sessions: &'a [Value], source: &Value) -> Option<&'a Value> {
    if source["platform"] != "local" || source["chat_id"].as_str().is_none_or(str::is_empty) {
        return None;
    }
    sessions
        .iter()
        .find(|v| v["source"]["platform"] == "local" && v["source"]["chat_id"] == source["chat_id"])
}
pub fn session_busy_mode(
    live: &Value,
    policy: Option<&Value>,
    runtime_default: &str,
) -> &'static str {
    let mode = |s: &str| match s {
        "queue" => Some("queue"),
        "interrupt" => Some("interrupt"),
        "steer" => Some("steer"),
        _ => None,
    };
    if let Some(v) = live["busy_input_mode"].as_str().and_then(mode) {
        return v;
    }
    let Some(policy) = policy else {
        return mode(runtime_default).unwrap_or("interrupt");
    };
    let fallback = if policy["source"] == "tui" {
        "queue"
    } else {
        "interrupt"
    };
    decode(policy, "config_json")
        .ok()
        .and_then(|v| v["display"]["busy_input_mode"].as_str().and_then(mode))
        .unwrap_or(fallback)
}
#[derive(Clone, Debug)]
pub struct PendingReasoning {
    pub principal: String,
    pub session: String,
    pub effort: Option<String>,
}
pub fn leave_rejected_persistent(
    pending: &mut Option<PendingReasoning>,
    owner: &str,
    sid: &str,
    result: &Value,
    current: &Value,
    ordinary_is_default: bool,
) {
    if pending.is_none()
        && result["failure_reason"] == "persistent_rejected"
        && current["enabled"] != false
        && current["effort"]
            .as_str()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("persistent"))
    {
        *pending = Some(PendingReasoning {
            principal: owner.into(),
            session: sid.into(),
            effort: (!ordinary_is_default).then(|| "medium".into()),
        });
    }
}
pub struct Settings<'a, R> {
    pub db: &'a Connection,
    pub runtime: &'a R,
    pub epoch: i64,
    pub connection: &'a AuthorityConnection,
    pub profile: &'a Value,
    pub persistent_offered: bool,
}
fn error(reason: &str) -> PersistenceError {
    AuthorityRefusal::new(reason).into()
}
impl<R: SessionRuntimeRepository> Settings<'_, R> {
    fn apply(&self, change: &PendingReasoning, nonce: &str) -> Result<(), PersistenceError> {
        if change.principal != self.connection.subject() || nonce.is_empty() {
            return Err(error("permission_denied"));
        }
        let sid = &change.session;
        let auth = json!({"session_id":sid});
        self.connection.session(&auth, "session:control")?;
        let row = get_session(self.db, sid)
            .map_err(|_| error("storage_unavailable"))?
            .ok_or_else(|| error("not_found"))?;
        let mutation = json!({"session_id":sid,"request_id":format!("reasoning-command:{nonce}"),
            "expected_revision":row["runtime_revision"],"expected_generation":row["runtime_generation"],
            "operation":"reasoning","payload":{"effort":change.effort}});
        let actor = Control {
            profile: self.connection.profile(),
            subject: self.connection.subject(),
            capabilities: &["session:control"],
        };
        mutate_session(
            self.runtime,
            self.epoch,
            &actor,
            self.connection.profile(),
            sid,
            &mutation,
            |_, _| {
                self.connection
                    .session(&auth, "session:control")
                    .map(|_| ())
                    .map_err(Into::into)
            },
            |_| false,
            |_, p, s| prepare_reasoning(p, s, self.profile, self.persistent_offered),
            |_, _| {},
        )?;
        Ok(())
    }
    pub fn commit_reasoning_command(
        &self,
        sid: &str,
        value: &str,
        persist_global: bool,
        local: bool,
        pending: &mut Option<PendingReasoning>,
        mut nonce: impl FnMut() -> String,
    ) -> Result<bool, PersistenceError> {
        let Some(effort) = command_effort(value, persist_global).filter(|_| local) else {
            return Ok(false);
        };
        let change = PendingReasoning {
            principal: self.connection.subject().into(),
            session: sid.into(),
            effort,
        };
        for _ in 0..FENCE_ATTEMPTS {
            match self.apply(&change, &nonce()) {
                Ok(()) => {
                    *pending = None;
                    return Ok(true);
                }
                Err(e) => match e.refusal_reason() {
                    Some("revision_conflict") => continue,
                    Some("session_busy" | "unknown_execution") => break,
                    _ => return Err(e),
                },
            }
        }
        *pending = Some(change);
        Ok(false)
    }
    pub fn apply_pending_reasoning(
        &self,
        pending: &mut Option<PendingReasoning>,
        nonce: &str,
    ) -> Result<bool, PersistenceError> {
        let Some(change) = pending.take() else {
            return Ok(false);
        };
        match self.apply(&change, nonce) {
            Ok(()) => Ok(true),
            Err(e)
                if matches!(
                    e.refusal_reason(),
                    Some("session_busy" | "unknown_execution" | "revision_conflict")
                ) =>
            {
                *pending = Some(change);
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
    pub fn defer_local_model_pick(
        &self,
        sid: &str,
        result: &Value,
        effort: &str,
        nonce: &str,
    ) -> Result<Value, &'static str> {
        self.connection
            .session(&json!({"session_id":sid}), "session:control")
            .map_err(|_| "permission_denied")?;
        let model = result["resolved_via_alias"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| result["new_model"].as_str())
            .filter(|s| !s.is_empty())
            .ok_or("invalid_params")?;
        if nonce.is_empty() {
            return Err("invalid_params");
        }
        let mut payload = json!({"model":model});
        if let Some(p) = result["target_provider"].as_str().filter(|s| !s.is_empty()) {
            payload["provider"] = json!(p);
        }
        if !effort.is_empty() {
            payload["reasoning"] = json!(effort);
        }
        let pick = DeferredPick {
            operation: PickOperation::Model,
            principal_id: self.connection.subject().into(),
            request_id: format!("typed-model:{nonce}"),
            payload: payload.as_object().cloned().ok_or("invalid_params")?,
            shown: None,
        };
        defer_pick(self.runtime, self.epoch, sid, &pick, None, None)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        failure_reason,
    }
}

pub const FENCE_ATTEMPTS: usize = 3;

crate::native::inputs::fields! {
    @module option_inputs;
    SessionReasoning {
        effort,
        enabled,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_provider ["provider"],
        set_reasoning ["reasoning"],
    }
}

crate::native::inputs::checks! {
    SessionReasoning {
        enabled_is_not_false ["enabled"] ne => false,
    }
}

use super::{
    session_controls::{denied, invalid, ControlResult},
    session_deferred_pick::{apply_pending, policy_or_defer},
    session_mutations::{mutation_error, policy_session_inner, PolicyOrigin, PolicyOwner},
};
use crate::persistence::authority::runtime::{DeferredRuntime, PickScope, PickState};

fn command_effort(value: &str, global: bool) -> Option<Option<String>> {
    let level = value.trim().to_ascii_lowercase();
    if level == "reset" {
        return (!global).then_some(None);
    }
    crate::amateras_constants::parse_reasoning_effort(&json!(level)).map(|_| Some(level))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandStatus {
    Ignored,
    Applied,
    Pending,
}

#[derive(Default, Debug)]
pub struct BoundaryReport {
    pub applied: Vec<Value>,
    pub refused: Vec<Value>,
    pub notifications: Vec<Value>,
}

/// In-memory commands are scoped to one owner and one local session. Durable
/// viewer selections live in the runtime store and are processed last.
pub struct TurnChanges {
    pub(super) profile: String,
    principal: String,
    sid: String,
    epoch: i64,
    repair: Option<Value>,
    reasoning: Option<PendingReasoning>,
    pub(super) workspace: Option<String>,
}
impl TurnChanges {
    pub fn new(actor: &AuthorityConnection, epoch: i64, sid: &str) -> ControlResult<Self> {
        let result = Self {
            profile: actor.profile().into(),
            principal: actor.subject().into(),
            sid: sid.into(),
            epoch,
            repair: None,
            reasoning: None,
            workspace: None,
        };
        result.check(actor, epoch)?;
        Ok(result)
    }
    fn check(&self, actor: &AuthorityConnection, epoch: i64) -> ControlResult<()> {
        if epoch <= 0 || self.epoch != epoch {
            return Err(AuthorityRefusal::new("stale_epoch"));
        }
        if actor.profile() != self.profile || actor.subject() != self.principal {
            return Err(denied());
        }
        let p = json!({"session_id":self.sid});
        actor.session(&p, "session:read")?;
        actor.session(&p, "session:control")?;
        Ok(())
    }
    pub fn pending_workspace(&self) -> Option<&str> {
        self.workspace.as_deref()
    }
    pub fn pending_reasoning(&self) -> Option<&PendingReasoning> {
        self.reasoning.as_ref()
    }
    pub fn clear_workspace(&mut self) {
        self.workspace = None
    }
    pub fn clear_reasoning(&mut self) {
        self.reasoning = None
    }
    pub fn rejected_persistent(&mut self, result: &Value, current: &Value, ordinary_default: bool) {
        leave_rejected_persistent(
            &mut self.reasoning,
            &self.principal,
            &self.sid,
            result,
            current,
            ordinary_default,
        )
    }
    pub fn bind<'a, R: DeferredRuntime, H: PolicyOwner>(
        &'a mut self,
        store: &'a R,
        epoch: i64,
        actor: &'a AuthorityConnection,
        host: &'a mut H,
        nonce: &'a mut dyn FnMut() -> String,
    ) -> ControlResult<TurnSettings<'a, R, H>> {
        self.check(actor, epoch)?;
        Ok(TurnSettings {
            changes: self,
            store,
            actor,
            host,
            nonce,
        })
    }
}

/// The host supplies a fresh nonce per write, including retries after a
/// concurrent edit. Never reuse a client request id for a command.
pub struct TurnSettings<'a, R, H> {
    pub(super) changes: &'a mut TurnChanges,
    store: &'a R,
    actor: &'a AuthorityConnection,
    host: &'a mut H,
    nonce: &'a mut dyn FnMut() -> String,
}
impl<R: DeferredRuntime, H: PolicyOwner> TurnSettings<'_, R, H> {
    pub(super) fn state(&self, operation: &str) -> ControlResult<PickState> {
        let c = &self.changes;
        self.host.authorize_policy(self.actor, &c.sid, operation)?;
        self.store
            .pick_state(PickScope {
                profile: &c.profile,
                principal: &c.principal,
                sid: &c.sid,
                epoch: c.epoch,
            })
            .map_err(mutation_error)
    }
    fn repair_publication(&mut self) -> ControlResult<()> {
        let c = &self.changes;
        if let Some(request) = &c.repair {
            policy_session_inner(
                self.store,
                c.epoch,
                &c.profile,
                self.actor,
                request,
                self.host,
                PolicyOrigin::Command,
            )?;
            self.changes.repair = None;
        }
        Ok(())
    }
    fn write(&mut self, op: &str, payload: &Value, command: bool) -> ControlResult {
        self.repair_publication()?;
        let prefix = match op {
            "workspace" => "project-tool-move",
            "reasoning" => "reasoning-command",
            "model" => "typed-model",
            _ => return Err(invalid()),
        };
        for attempt in 1..=FENCE_ATTEMPTS {
            let state = self.state(op)?;
            let nonce = (self.nonce)();
            let c = &self.changes;
            let request = format!("{prefix}:{nonce}");
            let p = json!({
                "session_id": c.sid, "request_id": request,
                "expected_revision": state.revision, "expected_generation": state.generation,
                "operation": op, "payload": payload
            });
            if nonce.trim().is_empty()
                || request.chars().count() > 1024
                || self
                    .store
                    .has_mutation_receipt(&c.principal, &c.sid, &request)
                    .map_err(mutation_error)?
            {
                return Err(AuthorityRefusal::new("admission_conflict"));
            }
            let result = if op == "model" {
                policy_or_defer(self.store, c.epoch, &c.profile, self.actor, &p, self.host)
            } else {
                policy_session_inner(
                    self.store,
                    c.epoch,
                    &c.profile,
                    self.actor,
                    &p,
                    self.host,
                    if command {
                        PolicyOrigin::Command
                    } else {
                        PolicyOrigin::Viewer
                    },
                )
            };
            // Publication may fail after SQLite committed. Repair it with the
            // original receipt instead of minting a second policy change.
            if result.is_err()
                && self
                    .store
                    .has_mutation_receipt(&c.principal, &c.sid, &request)
                    .map_err(mutation_error)?
            {
                self.changes.repair = Some(p);
                if op == "workspace" {
                    self.changes.clear_workspace()
                }
                if op == "reasoning" || op == "model" && payload.get("reasoning").is_some() {
                    self.changes.clear_reasoning()
                }
                return result;
            }
            if !matches!(&result,Err(e) if e.reason=="revision_conflict"&&attempt<FENCE_ATTEMPTS) {
                return result;
            }
        }
        unreachable!()
    }
    pub fn reasoning(&mut self, value: &str, global: bool) -> ControlResult<CommandStatus> {
        let Some(effort) = command_effort(value, global) else {
            return Ok(CommandStatus::Ignored);
        };
        match self.write("reasoning", &json!({"effort":effort}), false) {
            Ok(_) => {
                self.changes.clear_reasoning();
                Ok(CommandStatus::Applied)
            }
            Err(e)
                if self.changes.repair.is_none()
                    && matches!(
                        e.reason.as_str(),
                        "session_busy" | "unknown_execution" | "revision_conflict"
                    ) =>
            {
                self.changes.reasoning = Some(PendingReasoning {
                    session: self.changes.sid.clone(),
                    principal: self.changes.principal.clone(),
                    effort,
                });
                Ok(CommandStatus::Pending)
            }
            Err(e) => Err(e),
        }
    }
    pub fn model(&mut self, resolved: &Value, effort: &str) -> ControlResult {
        let model = resolved["resolved_via_alias"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| resolved["new_model"].as_str())
            .ok_or_else(invalid)?;
        let mut payload = json!({"model":model});
        if let Some(p) = resolved["target_provider"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            payload["provider"] = json!(p)
        }
        if !effort.is_empty() {
            payload["reasoning"] = json!(effort)
        }
        let report = self.write("model", &payload, false)?;
        if !effort.is_empty() && report["revision"].is_i64() && report["status"] != "deferred" {
            self.changes.clear_reasoning()
        }
        Ok(report)
    }
    /// Run under the local claim gate. Transient failures keep the command for
    /// the next boundary. A vanished folder cannot block the next request.
    pub fn before_claim(&mut self, reask: bool) -> ControlResult<BoundaryReport> {
        self.repair_publication()?;
        let mut report = BoundaryReport::default();
        for op in ["reasoning", "workspace"] {
            let payload = match op {
                "reasoning" => self
                    .changes
                    .reasoning
                    .as_ref()
                    .map(|r| json!({"effort":r.effort})),
                _ => self
                    .changes
                    .workspace
                    .as_ref()
                    .map(|cwd| json!({"cwd":cwd})),
            };
            let Some(payload) = payload else { continue };
            match self.write(op, &payload, true) {
                Ok(value) => report.applied.push(value),
                Err(e) if e.reason == "invalid_params" && self.changes.repair.is_none() => {
                    report.refused.push(json!({
                        "session_id":self.changes.sid, "operation":op,
                        "status":"refused", "reason":e.reason
                    }));
                }
                Err(e) => return Err(e),
            }
            if op == "reasoning" {
                self.changes.clear_reasoning()
            } else {
                self.changes.clear_workspace()
            }
        }
        let c = &self.changes;
        report.notifications = apply_pending(
            self.store, c.epoch, &c.profile, self.actor, &c.sid, self.host, reask,
        )?;
        Ok(report)
    }
}
