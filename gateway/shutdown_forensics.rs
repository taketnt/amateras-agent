//! Bounded shutdown evidence from host-supplied observations. No subprocesses or raw marker dumps.
use super::restart::{launchd_job_label, resolve_systemd_timeout_stop_sec};
use serde_json::{json, Value};
use std::collections::HashMap;
pub fn signal_name(signal: Option<i32>) -> String {
    match signal {
        None => "UNKNOWN",
        Some(1) => "SIGHUP",
        Some(2) => "SIGINT",
        Some(3) => "SIGQUIT",
        Some(15) => "SIGTERM",
        Some(10) if cfg!(target_os = "linux") => "SIGUSR1",
        Some(12) if cfg!(target_os = "linux") => "SIGUSR2",
        Some(30) if cfg!(target_os = "macos") => "SIGUSR1",
        Some(31) if cfg!(target_os = "macos") => "SIGUSR2",
        Some(n) => return format!("signal#{n}"),
    }
    .into()
}
fn field<'a>(status: &'a str, key: &str) -> Option<&'a str> {
    status
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.trim())
}
fn clean(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_control()).take(80).collect()
}
pub fn proc_summary(pid: u32, status: &str) -> Value {
    let mut out = json!({"pid":pid});
    if pid == 0 {
        return out;
    }
    for (src, dst) in [("Name", "name"), ("State", "state")] {
        if let Some(v) = field(status, src) {
            out[dst] = clean(v).into();
        }
    }
    if let Some(parent) = field(status, "PPid").and_then(|s| s.parse::<u32>().ok()) {
        out["ppid"] = parent.into();
    }
    if let Some(uid) = field(status, "Uid")
        .and_then(|s| s.split_whitespace().next())
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
    {
        out["uid"] = uid.into();
    }
    out
}
pub struct Observations<'a> {
    pub pid: u32,
    pub ppid: u32,
    pub ts: f64,
    pub monotonic: f64,
    pub signal: Option<i32>,
    pub env: &'a HashMap<String, String>,
    pub load: Option<f64>,
    pub takeover: Option<&'a Value>,
    pub planned_stop: Option<&'a Value>,
}
pub fn snapshot_shutdown_context(
    obs: &Observations<'_>,
    status: impl Fn(u32) -> Option<String>,
) -> Value {
    let own = status(obs.pid).unwrap_or_default();
    let systemd = obs.env.get("INVOCATION_ID").is_some_and(|s| !s.is_empty());
    let supervisor = if systemd {
        "systemd"
    } else if launchd_job_label(obs.env).is_some() {
        "launchd"
    } else {
        "none"
    };
    let mut out = json!({"ts":obs.ts,"ts_monotonic":obs.monotonic,"pid":obs.pid,"ppid":obs.ppid,
        "signal":signal_name(obs.signal),"signal_num":obs.signal,"under_systemd":systemd,"supervisor":supervisor,
        "self":proc_summary(obs.pid,&own),"parent":proc_summary(obs.ppid,&status(obs.ppid).unwrap_or_default())});
    if let Some(load) = obs.load.filter(|t| t.is_finite()) {
        out["loadavg_1m"] = load.into();
    }
    if let Some(pid) = field(&own, "TracerPid")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v != 0)
    {
        out["tracer_pid"] = pid.into();
        out["tracer"] = proc_summary(pid, &status(pid).unwrap_or_default());
    }
    if let Some(v) = obs.takeover {
        out["takeover_marker"] = true.into();
        out["takeover_marker_for_self"] =
            (v["target_pid"].as_u64() == Some(u64::from(obs.pid))).into();
    }
    if obs.planned_stop.is_some() {
        out["planned_stop_marker"] = true.into();
    }
    out
}
pub fn context_as_json(ctx: &Value) -> String {
    if ctx.is_object() {
        ctx.to_string()
    } else {
        "{}".into()
    }
}
pub fn format_context_for_log(ctx: &Value) -> String {
    let load = ctx["loadavg_1m"]
        .as_f64()
        .map_or_else(|| "?".to_string(), |v| format!("{v:.2}"));
    let mut s = format!(
        "signal={} under_systemd={} supervisor={} parent_pid={} parent_name={} loadavg_1m={load}",
        clean(ctx["signal"].as_str().unwrap_or("?")),
        if ctx["under_systemd"] == true {
            "yes"
        } else {
            "no"
        },
        clean(ctx["supervisor"].as_str().unwrap_or("?")),
        ctx["parent"]["pid"]
            .as_u64()
            .map_or_else(|| "?".to_string(), |v| v.to_string()),
        clean(ctx["parent"]["name"].as_str().unwrap_or("?"))
    );
    if !ctx["takeover_marker"].is_null() {
        s.push_str(if ctx["takeover_marker_for_self"] == true {
            " takeover_marker_present=self"
        } else {
            " takeover_marker_present=other"
        });
    }
    if !ctx["planned_stop_marker"].is_null() {
        s.push_str(" planned_stop_marker_present=yes");
    }
    if let Some(pid) = ctx["tracer_pid"].as_u64() {
        s.push_str(&format!(" tracer_pid={pid}"));
    }
    s
}
pub fn parse_systemd_duration_to_us(raw: &str) -> Option<u64> {
    let mut rest = raw.trim();
    let mut sum = 0_u64;
    while !rest.is_empty() {
        let n = rest
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        let value = rest[..n].parse::<f64>().ok()?;
        rest = &rest[n..];
        let n = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        let factor = match rest[..n].to_ascii_lowercase().as_str() {
            "us" => 1_u64,
            "ms" => 1_000,
            "" | "s" | "sec" => 1_000_000,
            "min" => 60_000_000,
            "h" | "hr" => 3_600_000_000,
            "d" => 86_400_000_000,
            "w" => 604_800_000_000,
            "month" => 2_629_800_000_000,
            "y" => 31_557_600_000_000,
            _ => return None,
        };
        let us = value * factor as f64;
        if !us.is_finite() || us >= u64::MAX as f64 {
            return None;
        }
        sum = sum.checked_add(us as u64)?;
        rest = rest[n..].trim_start();
    }
    (sum > 0).then_some(sum)
}
pub fn systemd_timeout_stop_us(output: &str) -> Option<u64> {
    output.lines().find_map(|line| {
        let raw = line.strip_prefix("TimeoutStopUSec=")?.trim();
        if raw.bytes().all(|b| b.is_ascii_digit()) {
            raw.parse().ok()
        } else {
            parse_systemd_duration_to_us(raw)
        }
    })
}
pub fn check_systemd_timing_alignment(
    under_systemd: bool,
    cgroup: &str,
    drain: f64,
    cron: f64,
    lookup: impl Fn(&str, bool) -> Option<String>,
) -> Option<Value> {
    if !under_systemd || !drain.is_finite() || !cron.is_finite() {
        return None;
    }
    let unit = cgroup
        .lines()
        .find_map(|line| line.trim().rsplit('/').find(|s| s.ends_with(".service")))?;
    if unit.starts_with('-') || unit.chars().any(char::is_control) {
        return None;
    }
    let us = [true, false]
        .into_iter()
        .find_map(|user| systemd_timeout_stop_us(&lookup(unit, user)?))?;
    let actual = us as f64 / 1_000_000.0;
    let expected = resolve_systemd_timeout_stop_sec(drain, cron, 10.0, 30.0, 60.0);
    Some(
        json!({"unit":unit,"timeout_stop_sec":actual,"drain_timeout":drain,"cron_drain_timeout":cron,
        "expected_min":expected,"mismatch":actual<(expected as f64)}),
    )
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_HOME", InputType::Text, None),
        Input::new("INVOCATION_ID", InputType::Text, None),
    ]
};

crate::native::inputs::fields! {
    @module runtime_inputs;
    Ctx {
        loadavg_1m,
        parent || {},
        planned_stop_marker,
        supervisor,
        takeover_marker,
        takeover_marker_for_self,
        tracer_pid,
        under_systemd,
    }
}

crate::native::inputs::required! {
    Ctx {
        tracer_pid,
        under_systemd,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Parent {
        name,
        pid,
    }
}

crate::native::inputs::assign! {
    Ctx {
        set_loadavg_1m ["loadavg_1m"],
        set_planned_stop_marker ["planned_stop_marker"],
        set_supervisor ["supervisor"],
        set_takeover_marker ["takeover_marker"],
        set_takeover_marker_for_self ["takeover_marker_for_self"],
        set_tracer ["tracer"],
        set_tracer_pid ["tracer_pid"],
        set_under_systemd ["under_systemd"],
    }
    Summary {
        set_ppid ["ppid"],
        set_uid ["uid"],
    }
}

crate::native::inputs::checks! {
    Ctx {
        has_tracer_pid ["tracer_pid"] truthy,
        planned_stop_marker_is_not_null ["planned_stop_marker"] ne => null,
        takeover_marker_is_not_null ["takeover_marker"] ne => null,
    }
}
