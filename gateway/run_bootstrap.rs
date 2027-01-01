use super::{run_runtime_init::Lifecycle, run_shutdown::resolve_gateway_exit_verdict};
use serde_json::Value;
use std::{fs, path::Path};
/// Match one process incarnation and the current marker. A rollback withdraws the pause.
pub fn current_store_pause(params: &Value, started: f64, marker: &Path) -> bool {
    if params["pid"].as_u64() != Some(u64::from(std::process::id()))
        || params["started"].as_f64() != Some(started)
    {
        return false;
    }
    let Some(expected) = params["store_pause"].as_str() else {
        return false;
    };
    fs::read(marker).is_ok_and(|bytes| bytes.into_iter().map(char::from).eq(expected.chars()))
}
pub fn start_gateway_run_runner(
    state: &Lifecycle,
    success: bool,
    shutdown_mcp: impl FnOnce(),
    shutdown_health: impl FnOnce(),
) -> Result<Option<bool>, i32> {
    if !success {
        shutdown_health();
        return Ok(Some(false));
    }
    if state.clean_exit {
        shutdown_health();
        return state.exit_code.map_or(Ok(Some(true)), Err);
    }
    if !state.running {
        shutdown_mcp();
        shutdown_health();
        return resolve_gateway_exit_verdict(
            state.shutdown,
            state.failure,
            state.exit_code,
            state.shutdown.signal,
        )
        .map(Some);
    }
    Ok(None)
}

/// Produce the runtime-specific response to a private identify request.
/// Never serialize the complete status, environment, parked reasons or headers.
pub fn identify_runtime(home: &Path, identity: &Value, descriptor: &Value) -> Value {
    use super::{control_socket::build_identify_payload, drain_control::RESTART_WAIT_REASON};
    use serde_json::json;
    use std::net::SocketAddr;

    let mut payload = build_identify_payload(home, identity, descriptor);
    let Some(protocol) = descriptor["runtime_protocol"].as_u64().filter(|n| *n > 0) else {
        return payload;
    };
    payload["runtime_protocol"] = protocol.into();
    if matches!(payload["supervisor"].as_str(), Some("manual" | "desktop")) {
        payload["supervisor"] = json!("none");
    }
    if let Some(id) = descriptor["instance_id"].as_str() {
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            || (payload.get("instance_id").is_some() && payload["instance_id"] != id)
        {
            payload["state"] = json!("conflict");
            return payload;
        }
        payload["instance_id"] = id.into();
    }
    if let Some(epoch) = descriptor["authority_epoch"].as_u64().filter(|n| *n > 0) {
        payload["authority_epoch"] = epoch.into();
    }
    if let Some(origin) = descriptor["api_origin"].as_str().filter(|s| {
        s.split_once("://").is_some_and(|(scheme, addr)| {
            matches!(scheme, "http" | "https")
                && !addr.contains('%')
                && addr
                    .parse::<SocketAddr>()
                    .is_ok_and(|a| a.ip().is_loopback() && a.port() > 0)
        })
    }) {
        payload["api_origin"] = origin.into();
    }
    let state = match descriptor["state"].as_str() {
        _ if descriptor["draining"] == true => "draining",
        Some(s @ ("ready" | "starting" | "draining" | "conflict" | "failed")) => s,
        _ => "failed",
    };
    payload["state"] = state.into();
    if state == "draining" {
        if let Some(reason @ (RESTART_WAIT_REASON | "idle_exit" | "replaced" | "update_paused")) =
            descriptor["drain_reason"].as_str()
        {
            payload["drain_reason"] = reason.into();
        }
    }
    let mut caps = Vec::new();
    if state == "ready" || payload["drain_reason"] == RESTART_WAIT_REASON {
        if let Some(items) = descriptor["capabilities"]
            .as_array()
            .filter(|v| v.iter().all(Value::is_string))
        {
            for cap in [
                "session-authority-v1",
                "durable-admission-v1",
                "event-replay-v1",
            ] {
                if items.iter().any(|v| v == cap) {
                    caps.push(cap);
                }
            }
        }
    }
    payload["capabilities"] = json!(caps);
    if let Some(parked) = descriptor["parked_profiles"].as_object() {
        let mut public = json!({});
        for name in parked.keys().filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        }) {
            public[name.as_str()] = json!("profile_parked");
        }
        payload["parked_profiles"] = public;
    }
    if descriptor["sessions_only"] == true {
        payload["sessions_only"] = true.into();
    }
    payload
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("MESSAGING_CWD", InputType::Text, None),
        Input::new("TERMINAL_CWD", InputType::Text, None),
        Input::new("TERMINAL_ENV", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    AgentCfg {
        environment_probe => true,
    }
}

crate::native::inputs::fields! {
    Params {
        force,
        only_if_draining,
        pid,
        started,
    }
    Payload {
        state,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        drain_reason,
    }
    Outcome {
        cancelled,
        not_paused,
        plan_restored,
    }
}

crate::native::inputs::required! {
    Descriptor {
        drain_reason,
    }
    Outcome {
        cancelled,
        plan_restored,
    }
    Params {
        store_pause,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        store_pause ["store_pause"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        environment_probe => true,
    }
}

crate::native::inputs::assign! {
    CronStartKwargs {
        set_can_dispatch ["can_dispatch"],
        set_default_profile ["default_profile"],
        set_profile_adapters ["profile_adapters"],
        set_profile_bot_platforms ["profile_bot_platforms"],
        set_profile_gate ["profile_gate"],
        set_profile_homes ["profile_homes"],
    }
    Payload {
        set_capabilities ["capabilities"] => [],
        set_drain_reason ["drain_reason"],
        set_supervisor ["supervisor"],
    }
}

crate::native::inputs::checks! {
    Descriptor {
        has_drain_reason ["drain_reason"] truthy,
    }
    Params {
        force_is_true ["force"] eq => true,
        only_if_draining_is_true ["only_if_draining"] eq => true,
    }
    Payload {
        state_is_draining ["state"] eq => "draining",
    }
}

#[cfg(test)]
mod identify_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identify_exposes_only_supported_public_fields() {
        let home = std::env::temp_dir().canonicalize().unwrap();
        let record = json!({"kind":"amateras-gateway","supervisor":"manual","instance_id":"abc","start_time":123});
        let mut runtime = json!({
            "instance_id":"abc","authority_epoch":1,"runtime_protocol":1,"api_origin":"http://127.0.0.1:8080",
            "state":"ready","served_profiles":[{"profile_id":"p","home":home,"env":"excluded-runtime-value"}],
            "parked_profiles":{"offline":"excluded-runtime-value"},"capabilities":["session-authority-v1","excluded-runtime-value"],
            "token":"excluded-runtime-value","env":{"secret":"excluded-runtime-value"}
        });
        let result = identify_runtime(&home, &record, &runtime);
        assert_eq!(result["supervisor"], "none");
        assert_eq!(result["launch_supervisor"], "manual");
        assert_eq!(result["start_time"].as_u64(), Some(123));
        assert_eq!(result["capabilities"], json!(["session-authority-v1"]));
        assert!(!result.to_string().contains("excluded-runtime-value"));
        runtime["draining"] = true.into();
        runtime["api_origin"] = json!("https://name:private@example.invalid");
        let draining = identify_runtime(&home, &record, &runtime);
        assert!(draining.get("api_origin").is_none());
        assert_eq!(draining["capabilities"], json!([]));
        runtime["drain_reason"] = json!("restart_wait");
        assert_eq!(
            identify_runtime(&home, &record, &runtime)["capabilities"],
            result["capabilities"]
        );
    }
}
