//! Read the local gateway heartbeat and lifecycle record without probing the host.
use crate::cron::jobs_time::{parse_aware, utc_iso};
use serde_json::{json, Value};
use std::{io::Read, path::Path};
pub const PRESSURE_CRITICAL: &str = "critical";
pub const PRESSURE_LEVELS: [&str; 4] = ["ok", PRESSURE_CRITICAL, "elevated", "unknown"];
pub const HEARTBEAT_FRESH_TTL_S: f64 = 150.0;
pub fn classify_pressure(available_kib: &Value, total_kib: &Value) -> &'static str {
    let Some(available) = available_kib.as_u64() else {
        return "unknown";
    };
    let total = total_kib.as_u64().unwrap_or(0);
    for (level, kib, percent) in [
        (PRESSURE_CRITICAL, 65536u64, 5u128),
        ("elevated", 131072, 15),
    ] {
        if available < kib || u128::from(available) * 100 < u128::from(total) * percent {
            return level;
        }
    }
    "ok"
}
fn read_json(path: &Path) -> Value {
    let Ok(file) = std::fs::File::open(path) else {
        return Value::Null;
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 1_048_576)
    {
        return Value::Null;
    }
    serde_json::from_reader(file.take(1_048_576)).unwrap_or_default()
}
pub fn collect_memory_status(home: &Path, now: f64) -> Value {
    let state = home.join("state");
    memory_status(
        &read_json(&state.join("gateway.heartbeat")),
        &read_json(&state.join("gateway.lifecycle.json")),
        now,
    )
}
pub fn memory_status(heartbeat: &Value, sentinel: &Value, now: f64) -> Value {
    let mem = &heartbeat["mem"];
    let sample = heartbeat["updated_at"]
        .as_str()
        .and_then(parse_aware)
        .filter(|_| mem.is_object());
    let pressure = if sample.is_some_and(|t| (0.0..=HEARTBEAT_FRESH_TTL_S).contains(&(now - t))) {
        classify_pressure(&mem["mem_available_kib"], &mem["mem_total_kib"])
    } else {
        "unknown"
    };
    let mb = |key: &str| mem[key].as_u64().map(|k| k / 1024);
    let watchdog = matches!(
        sentinel["prior_exit_reason"].as_str(),
        Some("loop_liveness_watchdog" | "shutdown_watchdog")
    );
    let scope = sentinel["prior_oom_kill_scope"]
        .as_str()
        .filter(|s| sentinel["prior_oom_kill_seen"] == true && matches!(*s, "host" | "cgroup"));
    json!({"pressure":pressure,"gateway_rss_mb":mb("rss_kib"),"system_total_mb":mb("mem_total_kib"),
        "system_available_mb":mb("mem_available_kib"),"swap_used_mb":mb("swap_used_kib"),
        "sampled_at":sample.map(utc_iso),"last_boot_unclean":sentinel["prior_unclean_exit"]==true,
        "last_boot_suspected_oom":sentinel["prior_suspected_oom"]==true,
        "last_boot_watchdog_exit":watchdog,"last_boot_memory_starved":watchdog&&sentinel["prior_host_memory_pressure"]==PRESSURE_CRITICAL,
        "last_boot_oom_kill":scope,"boot_id":sentinel["started_at"].as_str().filter(|s|!s.is_empty())})
}

pub const CRITICAL_AVAILABLE_FRACTION: f64 = 0.05;
pub const ELEVATED_AVAILABLE_FRACTION: f64 = 0.15;

crate::native::inputs::required! {
    Status {
        last_boot_watchdog_exit,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Heartbeat {
        mem,
        updated_at,
    }
    Mem {
        mem_available_kib,
        mem_total_kib,
    }
    Sentinel {
        prior_exit_reason,
        prior_host_memory_pressure,
        prior_oom_kill_scope,
        prior_oom_kill_seen,
        prior_suspected_oom,
        prior_unclean_exit,
        started_at,
    }
}

crate::native::inputs::assign! {
    Status {
        set_boot_id ["boot_id"],
        set_last_boot_oom_kill ["last_boot_oom_kill"],
        set_last_boot_suspected_oom ["last_boot_suspected_oom"],
        set_last_boot_unclean ["last_boot_unclean"],
        set_pressure ["pressure"],
        set_sampled_at ["sampled_at"],
    }
}

crate::native::inputs::checks! {
    Sentinel {
        has_prior_suspected_oom ["prior_suspected_oom"] truthy,
        has_prior_unclean_exit ["prior_unclean_exit"] truthy,
        prior_oom_kill_seen_is_true ["prior_oom_kill_seen"] eq => true,
    }
}
