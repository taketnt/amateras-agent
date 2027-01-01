//! Private listener replacement for a verified, current gateway instance.
use super::owner::{ListenerOwner, WorkerHost};
use crate::gateway::code_skew::CodeSkew;
use serde_json::{json, Value};
pub fn listener_identity<H: WorkerHost>(owner: &ListenerOwner<H>) -> Value {
    owner
        .pid()
        .map_or_else(|| json!({}), |pid| json!({"listener_pid":pid}))
}
pub struct RuntimeState<'a> {
    pub descriptor: &'a Value,
    pub draining: bool,
    pub restart_requested: bool,
}
pub fn replace_listener_verb<H: WorkerHost>(
    owner: &mut ListenerOwner<H>,
    state: RuntimeState<'_>,
    params: &Value,
    skew: &mut CodeSkew,
    fingerprint: impl FnOnce() -> Option<String>,
    diff: impl FnOnce(&str, &str) -> Option<Vec<u8>>,
) -> Result<Value, &'static str> {
    let instance = state.descriptor["instance_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("missing instance")?;
    if params["instance_id"] != instance
        || state.descriptor["state"] != "ready"
        || state.draining
        || state.restart_requested
    {
        return Err("gateway changed or not accepting a listener replacement");
    }
    let expected = params["listener_pid"]
        .as_u64()
        .and_then(|p| u32::try_from(p).ok())
        .filter(|p| *p > 0 && Some(*p) == owner.pid())
        .ok_or("no matching isolated listener")?;
    let disk = fingerprint();
    let moved = skew.moved_fingerprint(disk.as_deref());
    let pid = owner
        .replace(Some(expected))
        .map_err(|_| "listener replacement failed")?;
    if let Some(moved) = moved {
        skew.accept_listener_only_move(moved, diff)
    }
    Ok(json!({"pid":std::process::id(),"instance_id":instance,"listener_pid":pid}))
}

crate::native::inputs::fields! {
    Params {
        instance_id,
        listener_pid,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        instance_id,
        state,
    }
}

crate::native::inputs::required! {
    Descriptor {
        instance_id,
    }
}

crate::native::inputs::checks! {
    Descriptor {
        state_is_not_ready ["state"] ne => "ready",
    }
}
