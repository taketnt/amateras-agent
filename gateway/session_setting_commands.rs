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
            .is_some_and(|v| v.eq_ignore_ascii_case("persistent"))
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
        if !local || (persist_global && value == "reset") {
            return Ok(false);
        }
        let normalized = value.trim().to_lowercase();
        if !matches!(
            normalized.as_str(),
            "reset"
                | "none"
                | "minimal"
                | "low"
                | "medium"
                | "high"
                | "xhigh"
                | "max"
                | "persistent"
        ) {
            return Ok(false);
        }
        let change = PendingReasoning {
            principal: self.connection.subject().into(),
            session: sid.into(),
            effort: (normalized != "reset").then_some(normalized),
        };
        for _ in 0..3 {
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
