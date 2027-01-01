use super::gateway_health::GatewayMetric;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
pub fn previous_exit_class(status: &Value) -> &'static str {
    if status["last_boot_oom_kill"] == "cgroup" {
        "oom_kill_cgroup"
    } else if status["last_boot_memory_starved"] == true {
        "watchdog_memory_starved"
    } else if status["last_boot_watchdog_exit"] == true {
        "watchdog"
    } else if status["last_boot_oom_kill"] == "host" {
        "oom_kill_host"
    } else if status["last_boot_suspected_oom"] == true {
        "suspected_oom"
    } else if status["last_boot_unclean"] == true {
        "unclean"
    } else if status["boot_id"].as_str().is_some_and(|s| !s.is_empty()) {
        "none"
    } else {
        "unknown"
    }
}
#[derive(Default)]
pub struct MemoryCache(Option<(PathBuf, f64, Value)>);
impl MemoryCache {
    pub fn read(&mut self, home: &Path, now: f64) -> Value {
        if let Some((path, t, v)) = &self.0 {
            if path == home && (0.0..1.0).contains(&(now - t)) {
                return v.clone();
            }
        }
        let status = crate::gateway::memory_status::collect_memory_status(home, now);
        self.0 = Some((home.into(), now, status.clone()));
        status
    }
}
pub fn build_memory_health_metrics(base: &Value, status: &Value) -> Vec<GatewayMetric> {
    let pressure = match status["pressure"].as_str() {
        Some(s @ ("ok" | "elevated" | "critical")) => s,
        _ => "unknown",
    };
    [
        (
            "amateras.gateway.previous_exit",
            "amateras.previous_exit",
            previous_exit_class(status),
        ),
        (
            "amateras.gateway.memory_pressure",
            "amateras.memory_pressure",
            pressure,
        ),
    ]
    .into_iter()
    .map(|(name, k, v)| {
        let mut attributes = json!({});
        if let Some(id) = base["service.instance.id"].as_str().filter(|s| {
            s.strip_prefix("sha256:")
                .is_some_and(|part| part.len() == 24 && part.bytes().all(|b| b.is_ascii_hexdigit()))
        }) {
            attributes["service.instance.id"] = json!(id);
        }
        if let Some(release) = base["service.version"].as_str() {
            attributes["service.version"] = json!(super::redaction::version(release));
        }
        if let Some(mode) = base["amateras.supervision_mode"].as_str().filter(|v| {
            matches!(
                *v,
                "systemd" | "s6" | "container" | "launchd" | "manual" | "unknown"
            )
        }) {
            attributes["amateras.supervision_mode"] = json!(mode);
        }
        attributes[k] = json!(v);
        GatewayMetric {
            name,
            value: 1.0,
            attributes,
        }
    })
    .collect()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Status {
        boot_id,
    }
}

pub const STATUS_TTL_S: f64 = 1.0;

crate::native::inputs::required! {
    Status {
        pressure,
    }
}
