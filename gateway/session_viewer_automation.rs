//! Profile-bound dispatch for a viewer that owns automation scheduling.
use super::session_contract::{
    AuthorityRefusal, JsonObject, SessionActor, SessionRef, SessionResult,
};
use crate::persistence::housekeeping::state_meta::{MetaKeys, StateMetaRepository};
use serde_json::{json, Value};
use std::collections::HashMap;
fn permitted(kind: &str, call: &str) -> bool {
    let common = matches!(call, "state" | "set" | "pause" | "resume" | "clear");
    match kind {
        "goal" => {
            common
                || matches!(
                    call,
                    "mark_done"
                        | "add_subgoal"
                        | "remove_subgoal"
                        | "clear_subgoals"
                        | "add_gate"
                        | "remove_gate"
                        | "clear_gates"
                        | "wait_on"
                        | "wait_on_session"
                        | "wait_for_seconds"
                        | "stop_waiting"
                        | "is_waiting"
                        | "evaluate_after_turn"
                        | "start_blocker_verify"
                        | "abandon_blocker_verify"
                        | "command"
                )
        }
        "loop" => {
            common
                || matches!(
                    call,
                    "fire_tick" | "abandon_tick" | "complete_tick" | "goal_blocks_tick"
                )
        }
        "heartbeat" => common || matches!(call, "due_prompt" | "abandon_fire"),
        _ => false,
    }
}
pub struct Request<'a> {
    pub kind: &'a str,
    pub call: &'a str,
    pub args: Vec<Value>,
    pub kwargs: JsonObject,
}
pub fn parse(params: &Value) -> SessionResult<Request<'_>> {
    let invalid = || AuthorityRefusal::new("invalid_params");
    if params.as_object().ok_or_else(invalid)?.keys().any(|k| {
        !matches!(
            k.as_str(),
            "profile" | "session_id" | "kind" | "call" | "args" | "kwargs"
        )
    }) {
        return Err(invalid());
    }
    let kind = params["kind"].as_str().ok_or_else(invalid)?;
    let call = params["call"].as_str().ok_or_else(invalid)?;
    let args = if params["args"].is_null() {
        Vec::new()
    } else {
        params["args"].as_array().ok_or_else(invalid)?.clone()
    };
    let kwargs = if params["kwargs"].is_null() {
        JsonObject::new()
    } else {
        params["kwargs"].as_object().ok_or_else(invalid)?.clone()
    };
    if !permitted(kind, call) || kwargs.keys().any(|k| k.starts_with('_')) {
        return Err(invalid());
    }
    Ok(Request {
        kind,
        call,
        args,
        kwargs,
    })
}
pub trait Manager {
    fn physical_target(&self, target: &SessionRef) -> SessionResult<String>;
    fn invoke(&mut self, target: &str, request: &Request<'_>) -> Result<Value, (String, String)>;
    fn state(&self, target: &str, kind: &str) -> Value;
    fn publish(&mut self, target: &SessionRef);
}
fn snapshot(repo: &impl StateMetaRepository, target: &str) -> SessionResult<Vec<Option<String>>> {
    let keys = ["goal", "loop", "heartbeat"].map(|k| format!("{k}:{target}"));
    let refs = keys.each_ref().map(String::as_str);
    let keys = MetaKeys::new(&refs).map_err(|_| AuthorityRefusal::new("invalid_params"))?;
    repo.get_many(&keys)
        .map_err(|_| AuthorityRefusal::new("storage_unavailable"))
}
#[derive(Default)]
pub struct ViewerAutomation {
    pub drivers: HashMap<SessionRef, String>,
    pub heartbeat: HashMap<SessionRef, String>,
}
impl ViewerAutomation {
    pub fn viewer_driven(
        &self,
        target: &SessionRef,
        heartbeat: bool,
        subscribed: impl FnOnce(&str) -> bool,
    ) -> bool {
        let registry = if heartbeat {
            &self.heartbeat
        } else {
            &self.drivers
        };
        registry.get(target).is_some_and(|id| subscribed(id))
    }
    pub fn automation(
        &mut self,
        repo: &impl StateMetaRepository,
        manager: &mut impl Manager,
        actor: &SessionActor,
        target: &SessionRef,
        params: &Value,
    ) -> SessionResult<Value> {
        let req = parse(params)?;
        if target.session_id.is_empty()
            || params
                .get("session_id")
                .is_some_and(|v| v.as_str() != Some(target.session_id.as_str()))
            || params
                .get("profile")
                .is_some_and(|v| v.as_str() != Some(target.profile_id.as_str()))
        {
            return Err(AuthorityRefusal::new("invalid_params"));
        }
        actor.require(target, "session:control")?;
        let id = manager.physical_target(target)?;
        self.drivers
            .insert(target.clone(), actor.transport_id.clone());
        let read = matches!(req.call, "state" | "is_waiting" | "goal_blocks_tick");
        let before = read.then(|| snapshot(repo, &id)).transpose()?;
        let result = if req.call == "state" {
            Ok(Value::Null)
        } else {
            manager.invoke(&id, &req)
        };
        let mut out = match result {
            Ok(value) => json!({"value":value}),
            Err((kind, message)) => json!({"error":{"type":kind,"message":message}}),
        };
        out["state"] = manager.state(&id, req.kind);
        if req.kind == "heartbeat"
            && (req.call == "due_prompt"
                || matches!(req.call, "set" | "resume") && !out["value"].is_null())
        {
            self.heartbeat
                .insert(target.clone(), actor.transport_id.clone());
        }
        if before.is_none() || before != Some(snapshot(repo, &id)?) {
            manager.publish(target)
        }
        Ok(out)
    }
}

crate::native::inputs::fields! {
    Kwargs {
        contract,
        count_reply_misses => true,
        submitted_at,
        user_initiated,
        user_message || "",
        verify_at || 0.0,
    }
    Params {
        args || [],
        call,
        kind,
        kwargs || {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        value,
    }
}

crate::native::inputs::required! {
    Kwargs {
        contract,
    }
}

crate::native::inputs::assign! {
    Out {
        set_state ["state"],
    }
}

crate::native::inputs::checks! {
    Kwargs {
        user_initiated_is_true ["user_initiated"] eq => true,
    }
    Result {
        value_is_not_null ["value"] ne => null,
    }
}
