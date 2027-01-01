//! Verify an isolated listener handoff without restarting the owning gateway.
use crate::gateway::control_socket::CONTROL_PROTOCOL_VERSION;
use serde_json::{json, Value};

pub const LISTENER_PROTOCOL_VERSION: u64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub pid: u64,
    pub instance: String,
    pub listener: u64,
    pub started: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Replaced,
    Deferred,
    Unsupported,
    Failed,
    Indeterminate,
}

impl Status {
    pub fn result(self, profile: &str, old: &Owner, new_pid: Option<u64>, reason: &str) -> Value {
        let status = match self {
            Self::Replaced => "replaced",
            Self::Deferred => "deferred",
            Self::Unsupported => "unsupported",
            Self::Failed | Self::Indeterminate => "failed",
        };
        json!({"status":status,"profile":profile,"gateway_pid":old.pid,
            "old_listener_pid":old.listener,"new_listener_pid":new_pid,"instance_id":old.instance,
            "reason":reason,"needs_full_restart":self==Self::Unsupported,
            "indeterminate":self==Self::Indeterminate})
    }
}

fn positive(v: &Value) -> Option<u64> {
    v.as_u64().filter(|p| *p > 0)
}

pub fn validate_owner_identity(
    data: &Value,
    pid: Option<u64>,
    instance: Option<&str>,
    require_ready: bool,
) -> Result<Owner, Status> {
    if !data.is_object() {
        return Err(Status::Failed);
    }
    for (key, expected) in [
        ("protocol", CONTROL_PROTOCOL_VERSION),
        ("listener_protocol", LISTENER_PROTOCOL_VERSION),
    ] {
        if !data[key].is_null() && data[key].as_u64() != Some(expected) {
            return Err(Status::Unsupported);
        }
    }
    let actual = positive(&data["pid"]).ok_or(Status::Failed)?;
    if pid.is_some_and(|p| p != actual) {
        return Err(Status::Deferred);
    }
    if data.get("listener_pid").is_none() {
        return Err(Status::Unsupported);
    }
    let id = data["instance_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or(Status::Failed)?;
    if instance.is_some_and(|s| s != id)
        || data["state"] == "draining"
        || data["restart_requested"] == true
        || require_ready && data["state"] != "ready"
    {
        return Err(Status::Deferred);
    }
    Ok(Owner {
        pid: actual,
        instance: id.into(),
        listener: positive(&data["listener_pid"]).ok_or(Status::Deferred)?,
        started: data["start_time"].as_u64(),
    })
}

pub fn classify_control_failure(reached: bool, error: Option<&str>) -> Status {
    if !reached {
        return Status::Failed;
    }
    let Some(message) = error.map(str::to_ascii_lowercase) else {
        return Status::Indeterminate;
    };
    if message.contains("unknown verb") {
        return Status::Unsupported;
    }
    if message.contains("not accepting a listener replacement") {
        return Status::Deferred;
    }
    if [
        "timeout",
        "timed out",
        "malformed gateway control response",
        "response serialization failed",
        "response_too_large",
    ]
    .iter()
    .any(|s| message.contains(*s))
    {
        Status::Indeterminate
    } else {
        Status::Failed
    }
}

pub fn verify_replaced_identity(old: &Owner, reply: &Value, current: &Value) -> Status {
    let Some(new_pid) = positive(&reply["listener_pid"]) else {
        return Status::Indeterminate;
    };
    if (!reply["pid"].is_null() && reply["pid"] != old.pid)
        || (!reply["instance_id"].is_null() && reply["instance_id"] != old.instance.as_str())
    {
        return Status::Indeterminate;
    }
    if new_pid == old.listener {
        return Status::Failed;
    }
    if current["pid"] != old.pid
        || current["instance_id"] != old.instance.as_str()
        || old.started.is_some_and(|t| current["start_time"] != t)
    {
        return Status::Indeterminate;
    }
    match positive(&current["listener_pid"]) {
        Some(p) if p == new_pid => Status::Replaced,
        Some(p) if p == old.listener => Status::Failed,
        _ => Status::Indeterminate,
    }
}

/// The supplied host must already have checked runtime compatibility and
/// authorization. A lost acknowledgement never triggers a second replacement.
pub fn replace_isolated_listener(
    profile: &str,
    old: &Owner,
    mut identify: impl FnMut() -> Value,
    replace: impl FnOnce(&Owner) -> Result<Value, (bool, Option<String>)>,
) -> Value {
    match validate_owner_identity(&identify(), Some(old.pid), Some(&old.instance), true) {
        Ok(current)
            if current.listener == old.listener
                && old.started.is_none_or(|t| current.started == Some(t)) => {}
        Ok(_) => return Status::Deferred.result(profile, old, None, "owner changed"),
        Err(s) => return s.result(profile, old, None, "owner not eligible"),
    }
    match replace(old) {
        Err((reached, error)) => classify_control_failure(reached, error.as_deref()).result(
            profile,
            old,
            None,
            "replacement not acknowledged",
        ),
        Ok(reply) => {
            let status = verify_replaced_identity(old, &reply, &identify());
            if status == Status::Replaced {
                status.result(profile, old, positive(&reply["listener_pid"]), "")
            } else {
                status.result(profile, old, None, "replacement not confirmed")
            }
        }
    }
}

pub fn matches_regular_git_modes(value: &str) -> bool {
    matches!(value, "100644" | "100755")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        argv,
        ct,
        home,
        listener_instance_id ["_listener_instance_id"],
        listener_pid ["_listener_pid"],
        pid,
        profile,
    }
    Result {
        instance_id,
        listener_pid,
        pid,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        instance_id,
        listener_pid,
        pid,
    }
    Value {
        python_real,
        python_version,
        venv,
    }
}

crate::native::inputs::required! {
    Entry {
        home,
        pid,
    }
    Owner {
        listener_pid,
    }
    PostRuntime {
        python_real,
        python_version,
        venv,
    }
    PreRuntime {
        python_real,
        python_version,
        venv,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Owner {
        listener_pid ["listener_pid"],
    }
    Value {
        venv ["venv"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    EnvMap {
        pythonpath ["PYTHONPATH"],
        virtual_env ["VIRTUAL_ENV"],
    }
    Owner {
        instance_id,
        listener_pid,
        listener_protocol,
        pid,
        protocol,
        restart_requested,
        state,
    }
}

crate::native::inputs::checks! {
    Owner {
        restart_requested_is_true ["restart_requested"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restarted_gateway_cannot_confirm_old_request() {
        let mut v =
            json!({"pid":2,"listener_pid":3,"state":"ready","instance_id":"g","start_time":7});
        let old = validate_owner_identity(&v, None, None, true).unwrap();
        v["listener_pid"] = json!(4);
        assert_eq!(verify_replaced_identity(&old, &v, &v), Status::Replaced);
        v["start_time"] = json!(8);
        assert_eq!(
            verify_replaced_identity(&old, &v, &v),
            Status::Indeterminate
        );
    }

    #[test]
    fn no_retry_on_timeout_or_pending_restart() {
        assert_eq!(
            classify_control_failure(true, Some("timed out")),
            Status::Indeterminate
        );
        let v = json!({"pid":2,"listener_pid":3,"state":"ready","instance_id":"g","restart_requested":true});
        assert_eq!(
            validate_owner_identity(&v, None, None, true),
            Err(Status::Deferred)
        );
    }
}
