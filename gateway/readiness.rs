//! Read-only runtime probes. Configuration and disk snapshots are supplied by the selected profile.
use super::{disk_status::DiskUsage, platform_registry::SUPPORTED};
use crate::persistence::core::health::StorageHealth;
use serde_json::{json, Value};
pub const DISK_DEGRADED_PERCENT: f64 = 90.0;
pub enum ConfigProbe<'a> {
    Defaults,
    Document(&'a Value),
    Unavailable,
    Invalid,
}
pub fn probe_config(config: ConfigProbe<'_>) -> Value {
    match config {
        ConfigProbe::Defaults => json!({"status":"ok","detail":"using defaults"}),
        ConfigProbe::Unavailable => {
            json!({"status":"degraded","detail":"config backend unavailable"})
        }
        ConfigProbe::Invalid => json!({"status":"degraded","detail":"invalid config"}),
        ConfigProbe::Document(v) if v.is_null() || v.is_object() => json!({"status":"ok"}),
        ConfigProbe::Document(_) => {
            json!({"status":"degraded","detail":"top level is not a mapping"})
        }
    }
}
pub fn probe_disk(disk: Option<&DiskUsage>) -> Value {
    let Some(d) = disk else {
        return json!({"status":"degraded","detail":"disk usage unavailable"});
    };
    let pct = if d.total == 0 {
        0.0
    } else {
        (d.used as f64 / d.total as f64 * 1000.0).round_ties_even() / 10.0
    };
    json!({"status":if pct>=DISK_DEGRADED_PERCENT{"degraded"}else{"ok"},"used_percent":pct,"free_bytes":d.free})
}
pub fn probe_gateway(runtime: &Value) -> Value {
    let state = runtime["gateway_state"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown");
    let mut connected = 0;
    let mut total = 0;
    for platform in SUPPORTED {
        let Some(v) = runtime["platforms"].get(platform) else {
            continue;
        };
        total += 1;
        let status = v["state"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| v["status"].as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(status.as_str(), "connected" | "running" | "ok") {
            connected += 1
        }
    }
    json!({"status":if matches!(state,"running"|"draining"){"ok"}else{"degraded"},"state":state,"connected_platforms":connected,"platforms":total})
}
pub fn probe_session_store(runtime: &Value, db: &Value) -> Value {
    if db["detail"] == "corrupt" {
        return json!({"status":"unavailable","detail":"corrupt"});
    }
    let state = match runtime["session_store"]["status"].as_str() {
        Some(s @ ("ok" | "retrying" | "unavailable")) => s,
        _ if db["status"] == "ok" => "ok",
        _ => "unavailable",
    };
    json!({"status":state})
}
#[derive(Default)]
pub struct Queues {
    pub active_api_runs: i64,
    pub process_completions: i64,
    pub active_delegations: i64,
}
pub fn collect_runtime_readiness(
    health: &dyn StorageHealth,
    config: ConfigProbe<'_>,
    disk: Option<&DiskUsage>,
    configured_model: &str,
    runtime: &Value,
    queues: &Queues,
) -> Value {
    let probe = health.probe();
    let mut db = json!({"status":probe.status.as_str()});
    if let Some(detail) = probe.detail.filter(|s| !s.is_empty()) {
        db["detail"] = json!(detail)
    }
    let checks = json!({"state_db":db,"session_store":probe_session_store(runtime,&db),
        "config":probe_config(config),"model":{"status":if configured_model.trim().is_empty(){"degraded"}else{"ok"}},
        "disk":probe_disk(disk),"gateway":probe_gateway(runtime),
        "background_queues":{"status":"ok","active_api_runs":queues.active_api_runs.max(0),
            "process_completions":queues.process_completions.max(0),"active_delegations":queues.active_delegations.max(0)}});
    let healthy = checks
        .as_object()
        .is_some_and(|m| m.values().all(|v| v["status"] == "ok"));
    json!({"status":if healthy{"ok"}else{"degraded"},"checks":checks})
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    RuntimeStatus {
        gateway_state || "unknown",
        platforms,
        session_store,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    RuntimeStore {
        status || "unknown",
    }
    StateDbProbe {
        detail,
        status,
    }
}

crate::native::inputs::checks! {
    StateDbProbe {
        detail_is_corrupt ["detail"] eq => "corrupt",
    }
}
