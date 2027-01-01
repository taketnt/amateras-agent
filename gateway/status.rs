//! Read legacy PID records and project a multiplexed runtime into one profile.
use super::status_served::served_profile_mirror_platforms;
use serde_json::{json, Value};
use std::{fs, path::Path};
pub fn read_json_file(path: &Path, bare_pid_ok: bool) -> Option<Value> {
    let raw = fs::read_to_string(path).ok()?;
    let text = raw.trim_start_matches('\u{feff}').trim();
    let parsed = serde_json::from_str::<Value>(text).ok();
    if bare_pid_ok {
        if let Ok(pid) = text.parse::<u32>() {
            return Some(json!({"pid":pid}));
        }
    }
    parsed.filter(Value::is_object)
}
pub fn pid_from_record(record: &Value) -> Option<u32> {
    let v = &record["pid"];
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0)
}
pub fn start_time(record: &Value) -> Option<f64> {
    let v = &record["start_time"];
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite() && *n > 0.0)
}
pub fn start_times_agree(current: f64, recorded: f64) -> bool {
    current > 0.0 && recorded > 0.0 && (current - recorded).abs() <= 0.001
}
pub fn profile_platforms_from_multiplexer(runtime: &Value, profile: &str) -> Value {
    let mut own = served_profile_mirror_platforms(runtime, profile);
    let Some(platforms) = runtime["platforms"].as_object() else {
        return own;
    };
    let prefix = format!("{profile}:");
    for (key, entry) in platforms {
        if let Some(name) = key.strip_prefix(&prefix).filter(|_| entry.is_object()) {
            own[name] = entry.clone()
        }
    }
    if profile == "default" {
        for (key, entry) in platforms {
            if !key.contains(':') && entry.is_object() {
                own[key] = entry.clone()
            }
        }
    }
    own
}

/// Persist an intentional stop against a specific process incarnation.
pub fn write_planned_stop_marker(
    home: &Path,
    pid: u32,
    started: Option<u64>,
    now: f64,
) -> std::io::Result<()> {
    if pid == 0 || !now.is_finite() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid stop identity",
        ));
    }
    let stamp = crate::cron::jobs_time::utc_iso(now);
    if stamp.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid clock",
        ));
    }
    crate::utils::files::atomic_json_write(
        &home.join(".gateway-planned-stop.json"),
        &json!({"target_pid":pid,"target_start_time":started,"stopper_pid":std::process::id(),"written_at":stamp}),
    )
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_GATEWAY_LOCK_DIR", InputType::Text, None),
        Input::new("XDG_STATE_HOME", InputType::Text, None),
    ]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct GatewayLiveness {
        running: bool,
        pid: Option<i64>,
        source: String,
        health_body: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
        probe_error: bool => false,
        runtime: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
    }
}

crate::native::records::snapshot! {
    pub struct StormInfo {
        count: i64,
        window_s: f64,
        backoff_s: f64,
    }
}

pub fn matches_watchdog_exit_reasons(value: &str) -> bool {
    matches!(value, "loop_liveness_watchdog" | "shutdown_watchdog")
}

pub fn matches_drainable_gateway_states(value: &str) -> bool {
    matches!(value, "running" | "degraded")
}

crate::native::inputs::fields! {
    Payload {
        gateway_state,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        accepted,
        argv,
        kind,
        profile,
        start_time,
        target_start_time,
        written_at || "",
    }
}

pub const WINDOWS_LOCK_OFFSET: usize = 1024 * 1024;
pub const GATEWAY_RUNNING_PID_CACHE_TTL_SECONDS: f64 = 1.0;
pub const EPOCH_MIN_PLAUSIBLE: f64 = 946684800.0;
pub const RUNTIME_STATUS_STALE_TTL_S: usize = 120;
pub const TAKEOVER_MARKER_TTL_S: usize = 60;
pub const PLANNED_STOP_MARKER_TTL_S: usize = 60;
pub const PLANNED_STOP_MUTEX_WAIT_S: f64 = 2.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    PidRecord {
        start_time,
    }
}

crate::native::inputs::required! {
    Payload {
        platforms,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cmdline {
        gateway ["gateway"],
    }
    Filtered {
        gateway ["gateway"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    HealthBody {
        pid,
    }
    Identity {
        sha,
        version,
    }
    Rt {
        desired_state,
        exit_reason,
        gateway_state,
    }
    SessionStore {
        status || "",
    }
}

crate::native::inputs::edits! {
    Payload {
        setdefault_platforms insert ["platforms"] => {},
    }
}

crate::native::inputs::assign! {
    Payload {
        set_platforms ["platforms"],
        set_updated_at ["updated_at"],
    }
    Record {
        set_profile ["profile"],
    }
}

crate::native::inputs::checks! {
    Record {
        accepted_is_not_true ["accepted"] ne => true,
    }
    Rt {
        desired_state_is_not_stopped ["desired_state"] ne => "stopped",
        gateway_state_is_degraded ["gateway_state"] eq => "degraded",
        gateway_state_is_startup_failed ["gateway_state"] eq => "startup_failed",
    }
}
