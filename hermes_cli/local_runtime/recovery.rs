//! Reconcile a managed process against its persisted identity before reuse or cleanup.
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub ppid: u32,
    pub running: bool,
    pub created: f64,
    pub start_time: Option<u64>,
    pub executable: PathBuf,
}
pub enum Lookup {
    Present(Process),
    Absent,
    Unknown,
}
pub trait ProcessTable {
    fn windows(&self) -> bool;
    fn lookup(&self, pid: u32) -> Lookup;
    fn runtime_root(&self) -> &Path;
    fn models_dir(&self) -> &Path;
    fn state_modified(&self) -> Option<f64>;
    /// Verify exactly one matching API key locally. Return argv with the secret removed.
    fn verified_legacy_args(&self, process: &Process) -> Option<Vec<String>>;
}
pub fn read_state(path: &Path) -> Option<Value> {
    let mut state = crate::gateway::status::read_json_file(path, false)?;
    state.as_object_mut()?.remove("api_key");
    Some(state)
}
pub fn is_modern(s: &Value) -> bool {
    [
        "create_time",
        "executable",
        "owner_pid",
        "owner_create_time",
    ]
    .iter()
    .any(|&k| s.get(k).is_some())
}
fn pid(v: &Value) -> Option<u32> {
    u32::try_from(v.as_u64()?).ok().filter(|p| *p != 0)
}
fn birth(v: &Value) -> Option<f64> {
    v.as_f64().filter(|t| t.is_finite() && *t > 0.)
}
fn same_birth(proc: &Process, s: &Value, owner: bool) -> Option<bool> {
    let key = if owner {
        "owner_start_time"
    } else {
        "start_time"
    };
    if let Some(start) = birth(&s[key]) {
        let recorded = s[key].as_u64().unwrap_or(start as u64);
        return Some(proc.start_time?.abs_diff(recorded) <= 200);
    }
    Some(
        proc.created
            == birth(
                &s[if owner {
                    "owner_create_time"
                } else {
                    "create_time"
                }],
            )?,
    )
}
pub fn owner_is_dead(table: &impl ProcessTable, s: &Value) -> bool {
    let (Some(owner), Some(created)) = (pid(&s["owner_pid"]), birth(&s["owner_create_time"]))
    else {
        return false;
    };
    match table.lookup(owner) {
        Lookup::Absent => true,
        Lookup::Unknown => false,
        Lookup::Present(p) if p.pid == owner => {
            !p.running
                || if birth(&s["owner_start_time"]).is_some() {
                    same_birth(&p, s, true) == Some(false)
                } else {
                    p.created.is_finite() && p.created > created
                }
        }
        _ => false,
    }
}
pub fn recorded_process(table: &impl ProcessTable, s: &Value) -> Option<Process> {
    let id = pid(&s["pid"])?;
    let owner = pid(&s["owner_pid"])?;
    let exe = s["executable"].as_str().filter(|v| !v.is_empty())?;
    if owner == id || birth(&s["owner_create_time"])? > birth(&s["create_time"])? {
        return None;
    }
    let Lookup::Present(p) = table.lookup(id) else {
        return None;
    };
    if p.pid != id
        || !p.running
        || !same_birth(&p, s, false)?
        || p.executable != Path::new(exe)
        || table.windows() && p.ppid != owner
    {
        return None;
    }
    if p.ppid != 0 {
        match table.lookup(p.ppid) {
            Lookup::Unknown => return None,
            Lookup::Present(parent) if parent.pid != p.ppid => return None,
            Lookup::Present(parent) if parent.pid == owner => {
                if !same_birth(&parent, s, true)? {
                    return None;
                }
            }
            Lookup::Present(_) if table.windows() || !owner_is_dead(table, s) => return None,
            _ => {}
        }
    }
    Some(p)
}
pub fn loopback_port(base: &str) -> Option<u16> {
    let address = base
        .trim_end_matches('/')
        .strip_prefix("http://127.0.0.1:")?;
    let port = address.strip_suffix("/v1").unwrap_or(address);
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    port.parse().ok().filter(|p| *p != 0)
}
fn unique<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    let mut indices = args.iter().enumerate().filter(|(_, s)| s.as_str() == key);
    let i = indices.next()?.0;
    if indices.next().is_some() {
        return None;
    }
    args.get(i + 1).map(String::as_str)
}
pub fn legacy_recorded_process(table: &impl ProcessTable, s: &Value) -> Option<Process> {
    if is_modern(s) {
        return None;
    }
    let id = pid(&s["pid"])?;
    let Lookup::Present(p) = table.lookup(id) else {
        return None;
    };
    let root = table.runtime_root();
    let modified = table.state_modified()?;
    if p.pid != id
        || !p.running
        || !p.created.is_finite()
        || !modified.is_finite()
        || p.created <= 0.
        || p.created > modified
        || !root.is_absolute()
        || !p.executable.starts_with(root)
        || p.executable
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        || !matches!(
            p.executable
                .file_name()?
                .to_str()?
                .to_ascii_lowercase()
                .as_str(),
            "llama-server" | "llama-server.exe"
        )
    {
        return None;
    }
    let port = loopback_port(s["base_url"].as_str()?)?;
    let args = table.verified_legacy_args(&p)?;
    if unique(&args, "--host")? != "127.0.0.1" || unique(&args, "--port")? != port.to_string() {
        return None;
    }
    let preset = unique(&args, "--models-preset");
    let dir = unique(&args, "--models-dir");
    if args
        .iter()
        .filter(|x| matches!(x.as_str(), "--models-preset" | "--models-dir"))
        .count()
        != 1
    {
        return None;
    }
    if preset.is_none_or(|x| Path::new(x) != root.join("presets.ini"))
        && dir.is_none_or(|x| Path::new(x) != table.models_dir())
    {
        return None;
    }
    Some(p)
}
pub fn verified_process(table: &impl ProcessTable, s: &Value) -> Option<Process> {
    if is_modern(s) {
        recorded_process(table, s)
    } else {
        legacy_recorded_process(table, s)
    }
}
pub trait RecoveryHost: ProcessTable {
    /// Ok(None) is a confirmed missing file. Do not return credentials.
    fn state(&self) -> std::io::Result<Option<Value>>;
    fn approve_stop(&mut self, process: &Process) -> bool;
    /// Revalidate state generation and process identity atomically on the owned handle.
    fn stop_verified_tree(&mut self, process: &Process, timeout_seconds: u64) -> bool;
}
fn orphan(host: &impl ProcessTable, s: &Value) -> Option<Process> {
    let p = verified_process(host, s)?;
    if is_modern(s) {
        if !owner_is_dead(host, s) {
            return None;
        }
    } else if !host.windows()
        || p.ppid == 0
        || !matches!(host.lookup(p.ppid), Lookup::Absent)
        || p.executable
            .strip_prefix(host.runtime_root())
            .ok()?
            .components()
            .count()
            != 3
        || !p
            .executable
            .file_name()?
            .to_str()?
            .eq_ignore_ascii_case("llama-server.exe")
    {
        return None;
    }
    Some(p)
}
pub fn stop_recorded_orphan(host: &mut impl RecoveryHost) -> bool {
    let s = match host.state() {
        Ok(None) => return true,
        Ok(Some(s)) => s,
        Err(_) => return false,
    };
    let Some(id) = pid(&s["pid"]) else {
        return false;
    };
    if matches!(host.lookup(id), Lookup::Absent) {
        return true;
    }
    let Some(p) = orphan(host, &s) else {
        return false;
    };
    if !host.approve_stop(&p)
        || host.state().ok().flatten().as_ref() != Some(&s)
        || orphan(host, &s).as_ref() != Some(&p)
    {
        return false;
    }
    host.stop_verified_tree(&p, 5)
}
crate::native::inputs::fields! {
    @module result_inputs;
    State {
        owner_start_time,
        pid,
    }
}

crate::native::inputs::required! {
    State {
        base_url,
        create_time,
        executable,
        owner_create_time,
        owner_pid,
        pid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn partial_identity_never_falls_back() {
        assert!(is_modern(&json!({"owner_pid":null})));
        assert_eq!(loopback_port("http://127.0.0.1:9090/v1/"), Some(9090));
        assert_eq!(loopback_port("http://127.0.0.1:9090@example.com/v1"), None);
        let p = Process {
            pid: 1,
            ppid: 2,
            running: true,
            created: 12.,
            start_time: Some(1000),
            executable: "server".into(),
        };
        assert_eq!(
            same_birth(&p, &json!({"start_time":1200}), false),
            Some(true)
        );
        assert_eq!(
            same_birth(&p, &json!({"start_time":1201}), false),
            Some(false)
        );
    }
}
