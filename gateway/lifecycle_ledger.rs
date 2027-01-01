//! Process-local health samples and evidence for the previous gateway exit.
use super::memory_status::{classify_pressure, PRESSURE_CRITICAL};
use serde_json::{json, Value};
use std::{fs, path::Path};
fn fields(path: &Path, keys: &[(&str, &str)]) -> Value {
    let mut result = json!({});
    let raw = fs::read_to_string(path).unwrap_or_default();
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let mut words = line.split_whitespace();
        let Some(k) = words.next() else { continue };
        if let Some((_, name)) = keys.iter().find(|(key, _)| *key == k.trim_end_matches(':')) {
            let Some(v) = words.next().and_then(|s| s.parse::<u64>().ok()) else {
                return json!({});
            };
            result[*name] = json!(v);
        }
    }
    result
}
pub fn sample_memory() -> Value {
    let mut sample = fields(Path::new("/proc/self/status"), &[("VmRSS", "rss_kib")]);
    let mem = fields(
        Path::new("/proc/meminfo"),
        &[
            ("MemTotal", "mem_total_kib"),
            ("MemAvailable", "mem_available_kib"),
            ("SwapTotal", "total"),
            ("SwapFree", "free"),
        ],
    );
    for k in ["mem_total_kib", "mem_available_kib"] {
        if !mem[k].is_null() {
            sample[k] = mem[k].clone();
        }
    }
    if let (Some(total), Some(free)) = (mem["total"].as_u64(), mem["free"].as_u64()) {
        sample["swap_used_kib"] = json!(total.saturating_sub(free));
    }
    sample
}
pub fn sample_pressure_stall(root: &Path) -> Value {
    let mut out = json!({});
    'resource: for name in ["memory", "io"] {
        let Ok(data) = fs::read_to_string(root.join(name)) else {
            continue;
        };
        let mut sample = json!({});
        for line in data.lines() {
            let mut words = line.split_whitespace();
            let Some(kind @ ("some" | "full")) = words.next() else {
                continue;
            };
            for term in words {
                if let Some((key @ ("avg10" | "avg60"), s)) = term.split_once('=') {
                    let Ok(v) = s.parse::<f64>() else {
                        continue 'resource;
                    };
                    sample[format!("{kind}_{key}")] = json!(v);
                }
            }
        }
        if sample.as_object().is_some_and(|m| !m.is_empty()) {
            out[name] = sample;
        }
    }
    out
}
pub fn sample_oom_kills() -> Value {
    let mut out = fields(Path::new("/proc/vmstat"), &[("oom_kill", "host_oom_kills")]);
    if let Ok(id) = fs::read_to_string("/proc/sys/kernel/random/boot_id") {
        if !id.trim().is_empty() {
            out["boot_id"] = json!(id.trim());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(dir) = super::cgroup_cleanup::own_cgroup_path() {
            let count = fields(&dir.join("memory.events"), &[("oom_kill", "count")]);
            if let (Some(n), Ok(meta)) = (count["count"].as_u64(), dir.metadata()) {
                out["cgroup_id"] = json!(meta.ino());
                out["cgroup_oom_kills"] = json!(n);
            }
        }
    }
    out
}
fn oom_scope(s: &Value, hb: &Value, current: &Value, now: f64) -> Option<&'static str> {
    let t = crate::cron::jobs_time::parse_aware(hb["updated_at"].as_str()?)?;
    let prior = &hb["oom"];
    if hb["pid"].as_u64()? != s["pid"].as_u64()?
        || t < s["start_time"].as_f64()?
        || !(0.0..=900.0).contains(&(now - t))
        || prior["boot_id"].as_str()? != current["boot_id"].as_str()?
    {
        return None;
    }
    let (key, scope) = if prior["cgroup_id"].is_u64() && prior["cgroup_id"] == current["cgroup_id"]
    {
        ("cgroup_oom_kills", "cgroup")
    } else {
        ("host_oom_kills", "host")
    };
    (current[key].as_u64()? > prior[key].as_u64()?).then_some(scope)
}
/// The caller must confirm absence of the prior owner via process identity or the runtime lock.
pub fn unclean_exit_evidence(
    s: &Value,
    hb: &Value,
    owner_absent: bool,
    current: &Value,
    now: f64,
) -> Option<Value> {
    if !owner_absent || s["phase"] != "running" {
        return None;
    }
    let mut out = json!({"prior_pid":s["pid"],"prior_started_at":s["started_at"],"prior_start_time":s["start_time"]});
    if hb.as_object().is_some_and(|m| !m.is_empty()) {
        out["last_heartbeat_at"] = hb["updated_at"].clone();
    }
    let mem = &hb["mem"];
    if mem.is_object() {
        out["last_heartbeat_mem"] = mem.clone();
        if classify_pressure(&mem["mem_available_kib"], &mem["mem_total_kib"]) == PRESSURE_CRITICAL
        {
            out["suspected_oom"] = json!(true);
        }
    }
    if let Some(scope) = oom_scope(s, hb, current, now) {
        out["oom_kill_seen"] = json!(true);
        out["oom_kill_scope"] = json!(scope);
    }
    Some(out)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        ok,
        reason,
    }
}

pub const OOM_WINDOW_S: f64 = 900.0;
pub const STATE_DB_INTEGRITY_DEADLINE_S: f64 = 1800.0;

crate::native::inputs::required! {
    Claim {
        prior_oom_kill_seen,
    }
    Evidence {
        oom_kill_seen,
    }
    Prior {
        boot_id,
    }
    Record {
        seconds,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Record {
        result ["result"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Evidence {
        last_heartbeat_at,
        last_heartbeat_mem,
        oom_kill_scope,
        prior_pid,
        prior_started_at,
    }
    Hb {
        mem,
        oom,
        pid,
        updated_at,
    }
    Mem {
        mem_available_kib,
        mem_total_kib,
    }
    Now {
        boot_id,
        cgroup_id,
    }
    Prior {
        boot_id,
        cgroup_id,
    }
    Sentinel {
        create_time,
        exit_reason,
        host_memory_pressure,
        phase,
        pid,
        pidns,
        start_time,
    }
}

crate::native::inputs::edits! {
    Mem {
        pop_swap_free remove ["SwapFree"] => null,
        pop_swap_total remove ["SwapTotal"] => null,
    }
}

crate::native::inputs::assign! {
    Carry {
        set_prior_host_memory_pressure ["prior_host_memory_pressure"],
    }
    Claim {
        set_create_time ["create_time"],
        set_prior_suspected_oom ["prior_suspected_oom"] => true,
        set_prior_unclean_exit ["prior_unclean_exit"] => true,
    }
    Evidence {
        set_last_heartbeat_at ["last_heartbeat_at"],
        set_last_heartbeat_mem ["last_heartbeat_mem"],
        set_state_db_integrity ["state_db_integrity"],
        set_suspected_oom ["suspected_oom"] => true,
    }
    Exited {
        set_host_memory_pressure ["host_memory_pressure"],
    }
    Record {
        set_indexes ["indexes"],
        set_prior_pid ["prior_pid"],
        set_result ["result"],
        set_seconds ["seconds"],
    }
    Sample {
        set_boot_id ["boot_id"],
        set_swap_used_kib ["swap_used_kib"],
    }
}

crate::native::inputs::checks! {
    Evidence {
        has_oom_kill_seen ["oom_kill_seen"] truthy,
        has_suspected_oom ["suspected_oom"] truthy,
        prior_pid_is_not_null ["prior_pid"] ne => null,
    }
    Result {
        has_ok ["ok"] truthy,
    }
    Sentinel {
        phase_is_not_exited ["phase"] ne => "exited",
        phase_is_not_running ["phase"] ne => "running",
    }
}
