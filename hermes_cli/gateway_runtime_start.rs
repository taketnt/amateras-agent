//! Explicit local launch requests. The host must use a fresh process
//! environment, reject elevation and verify the executable and home again.
use crate::terminal_backends::{
    local_env_policy::{strip_supervised_process_identity, GATEWAY_PROFILE_PIN_ENV},
    terminal_scope::Variables,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const ON_DEMAND_RUN_FLAGS: &[&str] = &["--quiet", "--idle-exit"];
pub const SESSIONS_ONLY_RUN_FLAG: &str = "--sessions-only";
pub const SUPERVISOR_MARKER_ENV: &[&str] = &[
    "INVOCATION_ID",
    "JOURNAL_STREAM",
    "XPC_SERVICE_NAME",
    "LAUNCHD_SOCKET",
    "AMATERAS_LAUNCHD_LABEL",
    "AMATERAS_GATEWAY_EXTERNAL_SUPERVISOR",
    "AMATERAS_SUPERVISED_CHILD",
    "NOTIFY_SOCKET",
    "WATCHDOG_USEC",
    "WATCHDOG_PID",
];

pub fn strip_supervisor_markers(env: &mut Variables) {
    strip_supervised_process_identity(env);
    if env.get("INVOCATION_ID").is_some_and(|s| !s.is_empty()) {
        env.insert(GATEWAY_PROFILE_PIN_ENV.into(), "1".into());
    }
    env.retain(|name, _| {
        !SUPERVISOR_MARKER_ENV
            .iter()
            .any(|key| key.eq_ignore_ascii_case(name))
    });
}

pub fn on_demand_run_flags(sessions_only: bool) -> Vec<&'static str> {
    let mut flags = ON_DEMAND_RUN_FLAGS.to_vec();
    if sessions_only {
        flags.push(SESSIONS_ONLY_RUN_FLAG);
    }
    flags
}

pub fn unmanaged_run_flags(idle_exit: bool, sessions_only: bool, force: bool) -> Vec<&'static str> {
    let mut flags = if idle_exit {
        on_demand_run_flags(sessions_only)
    } else {
        vec!["--quiet"]
    };
    if force {
        flags.push("--force");
    }
    flags
}

pub fn stdio_log_path(home: &Path) -> PathBuf {
    home.join("logs").join("gateway-stdio.log")
}

pub fn stdio_log_size(home: &Path) -> u64 {
    stdio_log_path(home)
        .symlink_metadata()
        .ok()
        .filter(|m| m.is_file())
        .map_or(0, |m| m.len())
}

pub struct LaunchPlan {
    pub home: PathBuf,
    pub arguments: Vec<&'static str>,
    pub environment: Variables,
    pub log: PathBuf,
    pub deadline: f64,
}

pub trait LaunchHost {
    fn launch_clock(&self) -> f64;
    fn elevation_safe(&self) -> bool;
    fn profile_pinned(&self) -> bool;
    fn authorize_launch(&self, plan: &LaunchPlan) -> bool;
    /// Start only the installed Rust executable. Recheck lock ownership and
    /// ACLs, detach with closed stdin and inherited descriptors disabled.
    fn start_verified(&self, plan: &LaunchPlan) -> Result<u32, &'static str>;
}

pub fn spawn_unmanaged_gateway(
    host: &impl LaunchHost,
    home: &Path,
    deadline: f64,
    idle_exit: bool,
    sessions_only: bool,
    force: bool,
) -> Result<u32, &'static str> {
    if !host.elevation_safe() {
        return Err("client_elevated");
    }
    let home =
        crate::gateway::runtime_ownership::canonical_home(home).map_err(|_| "invalid_home")?;
    let now = host.launch_clock();
    if !deadline.is_finite() || !now.is_finite() || now >= deadline {
        return Err("deadline");
    }
    let mut arguments = Vec::new();
    if !home.parent().is_some_and(|p| p.ends_with("profiles")) {
        arguments.extend(["--profile", "default"]);
    }
    arguments.extend(["gateway", "run"]);
    arguments.extend(unmanaged_run_flags(idle_exit, sessions_only, force));
    let mut environment = Variables::from([
        (
            "AMATERAS_HOME".into(),
            home.to_str().ok_or("invalid_home")?.to_owned(),
        ),
        ("AMATERAS_GATEWAY_DETACHED".into(), "1".into()),
    ]);
    if host.profile_pinned() {
        environment.insert(GATEWAY_PROFILE_PIN_ENV.into(), "1".into());
    }
    let plan = LaunchPlan {
        log: stdio_log_path(&home),
        home,
        arguments,
        environment,
        deadline,
    };
    if !host.authorize_launch(&plan) {
        return Err("authorization");
    }
    let now = host.launch_clock();
    if !now.is_finite() || now >= deadline {
        return Err("deadline");
    }
    let pid = host.start_verified(&plan)?;
    if pid == 0 {
        Err("spawn_failed")
    } else {
        Ok(pid)
    }
}

pub fn start_detached_replacement(
    host: &impl LaunchHost,
    home: &Path,
    force: bool,
) -> Result<u32, &'static str> {
    spawn_unmanaged_gateway(host, home, host.launch_clock() + 30.0, false, false, force)
}

/// Only a host-redacted excerpt may be returned to the client. A missing
/// redaction verdict suppresses the excerpt altogether.
pub fn startup_failure_report(
    log: &[u8],
    offset: usize,
    status: i32,
    pid: Option<u32>,
    state: &Value,
    redact: impl FnOnce(&str) -> Option<String>,
) -> String {
    let start = offset
        .max(log.len().saturating_sub(64 * 1024))
        .min(log.len());
    let text = String::from_utf8_lossy(&log[start..]);
    let mut lines: Vec<_> = text
        .lines()
        .map(str::trim_end)
        .filter(|s| !s.is_empty() && !s.trim_start().starts_with(['┌', '│', '├', '└']))
        .rev()
        .take(15)
        .collect();
    lines.reverse();
    let mut excerpt = lines.join("\n");
    if excerpt.is_empty() && pid.is_some() && state["pid"].as_u64() == pid.map(u64::from) {
        excerpt = state["exit_reason"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(2000)
            .collect();
    }
    let body = redact(&excerpt)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "(no public output)".into());
    format!("The gateway exited with status {status} before it could serve.\n{body}")
}

pub const TAIL_LINES: usize = 15;
pub const TAIL_BYTES: usize = 64 * 1024;

crate::native::inputs::required! {
    StatusFile {
        exit_reason,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    StatusFile {
        exit_reason,
        pid,
    }
}

crate::native::inputs::checks! {
    StatusFile {
        has_exit_reason ["exit_reason"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sessions_only_is_on_demand() {
        assert_eq!(unmanaged_run_flags(false, true, false), ["--quiet"]);
        assert_eq!(
            unmanaged_run_flags(true, true, true),
            ["--quiet", "--idle-exit", "--sessions-only", "--force"]
        );
        let mut env = Variables::from([("INVOCATION_ID".into(), "unit".into())]);
        strip_supervisor_markers(&mut env);
        assert_eq!(
            env,
            Variables::from([(GATEWAY_PROFILE_PIN_ENV.into(), "1".into())])
        );
    }

    #[test]
    fn unrelated_exit_reason_is_not_shown() {
        let state = json!({"pid":3,"exit_reason":"private"});
        let report = startup_failure_report(b"", 0, 1, Some(4), &state, |s| Some(s.into()));
        assert!(!report.contains("private"));
        assert!(
            !startup_failure_report(b"private", 0, 1, None, &state, |_| None).contains("private")
        );
    }
}
