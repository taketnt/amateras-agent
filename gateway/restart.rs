use std::{collections::HashMap, path::Path};
pub const GATEWAY_FATAL_CONFIG_EXIT_CODE: i32 = 78;
pub const GATEWAY_SERVICE_RESTART_EXIT_CODE: i32 = 75;
pub const EXTERNAL_GATEWAY_SUPERVISOR_ENV: &str = "AMATERAS_GATEWAY_EXTERNAL_SUPERVISOR";
pub const LAUNCHD_LABEL_ENV: &str = "AMATERAS_LAUNCHD_LABEL";
pub const LAUNCHD_STOP_CLEANUP_RESERVE_S: f64 = 10.0;
pub const LAUNCHD_WATCHDOG_DUMP_MARGIN_S: f64 = 2.0;
pub fn map_fatal_config_exit_for_launchd(code: i32) -> i32 {
    if code == GATEWAY_FATAL_CONFIG_EXIT_CODE {
        0
    } else {
        code
    }
}
pub fn parse_launchd_exit_timeout(output: &str) -> Option<f64> {
    output.lines().find_map(|line| {
        let (label, raw) = line.split_once('=')?;
        let value = raw.trim();
        if label.trim() != "exit timeout" || !value.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        value.parse().ok()
    })
}
pub fn launchd_job_label(env: &HashMap<String, String>) -> Option<&str> {
    ["XPC_SERVICE_NAME", LAUNCHD_LABEL_ENV]
        .into_iter()
        .filter_map(|k| env.get(k))
        .map(|s| s.trim())
        .find(|s| s.starts_with("ai.amateras"))
}
pub fn read_launchd_exit_timeout_s(
    uid: u32,
    label: &str,
    print: impl FnOnce(&str) -> Option<String>,
) -> Option<f64> {
    let domain = if uid == 0 {
        "system".into()
    } else {
        format!("gui/{uid}")
    };
    parse_launchd_exit_timeout(&print(&format!("{domain}/{label}"))?)
}
pub fn resolve_launchd_capped_drain(timeout: f64, budget: Option<f64>, reserve: f64) -> f64 {
    let drain = timeout.max(0.0);
    match budget {
        Some(s) if s > 0.0 => drain.min((s - reserve.max(0.0)).max(0.0)),
        _ => drain,
    }
}
pub fn effective_stop_drain_timeout(timeout: f64, signal: bool, budget: Option<f64>) -> f64 {
    if signal {
        resolve_launchd_capped_drain(timeout, budget, LAUNCHD_STOP_CLEANUP_RESERVE_S)
    } else {
        timeout
    }
}
pub fn effective_stop_watchdog_delay(delay: f64, signal: bool, budget: Option<f64>) -> f64 {
    resolve_launchd_capped_drain(
        delay,
        budget.filter(|_| signal),
        LAUNCHD_WATCHDOG_DUMP_MARGIN_S,
    )
}
pub fn is_global_startup_conflict(code: &str) -> bool {
    let code = code.trim().to_ascii_lowercase();
    code == "lock_conflict" || code.ends_with("_lock")
}
pub fn is_foreign_startup_conflict(code: &str, own: Option<&str>) -> bool {
    is_global_startup_conflict(code) && Some(code) != own
}
pub fn is_gateway_supervisor_process(env: &HashMap<String, String>) -> bool {
    let set = |key: &str| env.get(key).is_some_and(|v| !v.is_empty());
    set("INVOCATION_ID")
        || set("AMATERAS_S6_SUPERVISED_CHILD")
        || env
            .get("XPC_SERVICE_NAME")
            .is_some_and(|s| !s.is_empty() && s != "0")
        || launchd_job_label(env).is_some()
        || env.get(EXTERNAL_GATEWAY_SUPERVISOR_ENV).is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}
pub fn is_supervised_gateway_launch(env: &HashMap<String, String>) -> bool {
    env.get("AMATERAS_SUPERVISED_CHILD")
        .is_some_and(|v| !v.is_empty())
        || is_gateway_supervisor_process(env)
}
pub fn is_container_restart_context() -> bool {
    Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists()
}
pub fn parse_timeout_keeping_zero(raw: Option<&str>, default: f64, finite: bool) -> f64 {
    raw.and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|n| !finite || n.is_finite())
        .map_or(default, |n| n.max(0.0))
}
pub fn resolve_cron_drain_budget(
    drain: f64,
    cron: f64,
    watchdog: f64,
    elapsed: f64,
    reserve: f64,
) -> f64 {
    let ceiling = watchdog.max(0.0) - elapsed.max(0.0) - reserve.max(0.0);
    drain.max(0.0).max(cron.max(0.0).min(ceiling))
}
pub fn resolve_systemd_timeout_stop_sec(
    drain: f64,
    cron: f64,
    reserve: f64,
    headroom: f64,
    floor: f64,
) -> u64 {
    let budget = if cron > 0.0 {
        cron + reserve.max(0.0)
    } else {
        0.0
    };
    floor.max(0.0).max(drain.max(budget) + headroom.max(0.0)) as u64
}
pub fn resolve_restart_exit_wait_budget(drain: f64, after: f64, cron: f64, headroom: f64) -> f64 {
    if !drain.is_finite() || !cron.is_finite() {
        return f64::INFINITY;
    }
    after.max(0.0)
        + resolve_systemd_timeout_stop_sec(drain, cron, 10.0, 30.0, 60.0) as f64
        + headroom.max(0.0)
}

crate::native::patterns::compiled!(
    LAUNCHD_EXIT_TIMEOUT_PATTERN,
    r#"(?m)^\s*exit timeout\s*=\s*(\d+)\s*$"#
);

pub const DEFAULT_GATEWAY_POST_INTERRUPT_GRACE_TIMEOUT: f64 = 5.0;
pub const CRON_DRAIN_CLEANUP_RESERVE_S: f64 = 10.0;
pub const SYSTEMD_STOP_HEADROOM_S: f64 = 30.0;
pub const SYSTEMD_TIMEOUT_STOP_SEC_FLOOR: f64 = 60.0;
pub const LAUNCHD_GUI_EXIT_TIMEOUT_CLAMP_S: usize = 60;
