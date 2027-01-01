//! Evidence and lock requirements for an explicitly requested local cleanup.
use crate::gateway::control_socket::launch_supervisor;
use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

fn busy(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, reason.to_owned())
}

fn pid(v: &Value) -> io::Result<u32> {
    v["pid"]
        .as_u64()
        .and_then(|p| u32::try_from(p).ok())
        .filter(|p| *p > 0)
        .ok_or_else(|| busy("invalid process identity"))
}

pub fn manual_gateway_identity<'a>(
    home: &Path,
    identity: Option<&'a Value>,
    pid_live: bool,
) -> io::Result<Option<&'a Value>> {
    let Some(id) = identity else {
        if pid_live {
            return Err(busy("live gateway without verified control identity"));
        }
        return Ok(None);
    };
    if id["amateras_home"].as_str().map(Path::new) != Some(home) {
        return Err(busy("gateway home mismatch"));
    }
    if launch_supervisor(id) != Some("manual") {
        return Err(busy("gateway is supervisor managed"));
    }
    if id
        .get("served_profiles")
        .is_some_and(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))
    {
        return Err(busy("gateway serves multiple profiles"));
    }
    pid(id)?;
    if id["start_time"].is_null() {
        return Err(busy("missing gateway start time"));
    }
    Ok(Some(id))
}

pub fn pause_acked(response: &Value, identity: &Value) -> bool {
    pid(identity).is_ok()
        && response["pid"] == identity["pid"]
        && (response["pausing"] == true || response["already_stopping"] == true)
}

pub fn drain_timeout(response: &Value) -> Duration {
    Duration::from_secs_f64(
        (response["drain_timeout"].as_f64().unwrap_or(30.) + 5.).clamp(5., 120.),
    )
}

pub enum Process {
    Gone,
    Live(Option<Value>),
}

pub fn refuse_writers(
    backends: &[Value],
    cron: &[Value],
    mut lookup: impl FnMut(u32) -> io::Result<Process>,
) -> io::Result<()> {
    for row in backends {
        if !matches!(row["purpose"].as_str(), Some("serve" | "dashboard")) {
            continue;
        }
        if let Process::Live(current) = lookup(pid(row)?)? {
            if current.as_ref().is_none_or(|t| {
                t.is_null() || row["start_time"].is_null() || *t == row["start_time"]
            }) {
                return Err(busy("active backend"));
            }
        }
    }
    for row in cron {
        if !matches!(row["status"].as_str(), Some("claimed" | "running")) {
            continue;
        }
        if row["handoff_pending"] == true || row["handoff_pending"].as_i64().is_some_and(|n| n != 0)
        {
            return Err(busy("cron handoff pending"));
        }
        if let Process::Live(current) = lookup(pid(row)?)? {
            if current.as_ref().is_none_or(|t| {
                t.is_null()
                    || row["process_started_at"].is_null()
                    || *t == row["process_started_at"]
            }) {
                return Err(busy("active cron execution"));
            }
        }
    }
    Ok(())
}

pub trait Holders {
    type Lease;
    /// Lock all paths in order, without waiting. Refuse links or incomplete scans.
    fn lock_all(&self, home: &Path, paths: &[PathBuf]) -> io::Result<Self::Lease>;
    fn gateway(&self, home: &Path) -> io::Result<(Option<Value>, bool)>;
    fn backends(&self, machine: &Path) -> io::Result<Vec<Value>>;
    fn cron(&self, home: &Path) -> io::Result<Vec<Value>>;
    fn live_sessions(&self, home: &Path) -> io::Result<Vec<u32>>;
    fn process(&self, pid: u32) -> io::Result<Process>;
}

pub fn lock_paths(home: &Path) -> io::Result<Vec<PathBuf>> {
    Ok(vec![
        crate::agent::checkpoints::pruning::store_lock_path(&home.join("checkpoints"))?,
        home.join("gateway.lock"),
        home.join("runtime/active_sessions.lock"),
        home.join(".backup.lock"),
        home.join("cron/.tick.lock"),
    ])
}

pub fn quiescent_home<H: Holders>(host: &H, home: &Path, machine: &Path) -> io::Result<H::Lease> {
    if !home.is_absolute() || home.canonicalize()? != home || machine.canonicalize()? != machine {
        return Err(busy("unverified home"));
    }
    let lease = host.lock_all(home, &lock_paths(home)?)?;
    let (identity, running) = host.gateway(home)?;
    if manual_gateway_identity(home, identity.as_ref(), running)?.is_some() {
        return Err(busy("stop the manual gateway before removing data"));
    }
    if home != machine {
        let (root, running) = host.gateway(machine)?;
        if let Some(id) = root {
            let served = id["served_profiles"]
                .as_array()
                .ok_or_else(|| busy("unknown gateway scope"))?;
            let name = home
                .file_name()
                .and_then(|p| p.to_str())
                .ok_or_else(|| busy("invalid profile name"))?;
            if served.iter().any(|s| !s.is_string() || s == name) {
                return Err(busy("profile served by multiplexer"));
            }
        } else if running {
            return Err(busy("unknown gateway scope"));
        }
    }
    if !host.live_sessions(home)?.is_empty() {
        return Err(busy("active chat sessions"));
    }
    refuse_writers(&host.backends(machine)?, &host.cron(home)?, |pid| {
        host.process(pid)
    })?;
    Ok(lease)
}

pub fn lookup_owner_stop_hints(key: &str) -> Option<&'static str> {
    match key {
        "systemd" => Some("stop its systemd unit with systemctl before retrying"),
        "launchd" => Some("stop its LaunchAgent with launchctl before retrying"),
        "desktop" => Some("quit the owning desktop app before retrying"),
        "external" => Some("stop the gateway through its external supervisor before retrying"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Response {
        already_stopping,
        drain_timeout => 30.0,
        pausing,
        pid,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        handoff_pending,
        pid,
        process_started_at,
        purpose,
    }
}

crate::native::inputs::required! {
    Entry {
        pid,
    }
    Row {
        id,
        pid,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Response {
        pausing_or_already_stopping ["pausing", "already_stopping"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        pid,
        start_time,
    }
}

crate::native::inputs::checks! {
    Identity {
        has_served_profiles ["served_profiles"] truthy,
    }
    Row {
        has_handoff_pending ["handoff_pending"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pid_reuse_and_missing_start_time() {
        let cron = [json!({"status":"running","pid":3,"process_started_at":10})];
        assert!(refuse_writers(&[], &cron, |_| Ok(Process::Live(None))).is_err());
        assert!(refuse_writers(&[], &cron, |_| Ok(Process::Live(Some(json!(11))))).is_ok());
        assert!(!pause_acked(&json!({"pausing":true}), &json!({})));
        assert_eq!(drain_timeout(&json!({"drain_timeout":200})).as_secs(), 120);
    }
}
