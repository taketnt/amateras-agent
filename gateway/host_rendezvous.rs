//! Host-role discovery. A private OS lock and atomic record updates remain with the host.
use super::{host_topology, status::start_times_agree};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
pub const HOST_PROTOCOL_VERSION: u64 = 1;
pub const HOST_IDENTITY_PATH: &str = "/api/host/identity";
pub const PROBE_TIMEOUT_S: f64 = 2.0;
pub const ROLE_GATEWAY: &str = "gateway";
pub const ROLE_SERVE: &str = "serve";
fn role_ok(role: &str) -> bool {
    matches!(role, ROLE_GATEWAY | ROLE_SERVE)
}
pub fn record_path(dir: &Path, role: &str) -> Option<PathBuf> {
    (dir.is_absolute() && role_ok(role)).then(|| dir.join(format!("host-{role}.json")))
}
pub fn lock_path(dir: &Path, role: &str) -> Option<PathBuf> {
    Some(record_path(dir, role)?.with_extension("lock"))
}
#[derive(Clone)]
pub struct HostRecord {
    pub role: String,
    pub home: PathBuf,
    pub pid: u32,
    pub create_time: Option<f64>,
    pub start_time: Option<u64>,
    pub boot_epoch: String,
    pub host: String,
    pub port: Option<u16>,
    pub protocol_version: u64,
    pub profiles: Vec<String>,
    pub updated_at: String,
}
impl HostRecord {
    pub fn from_json(v: &Value) -> Option<Self> {
        let role = v["role"].as_str()?;
        let pid = u32::try_from(v["pid"].as_u64()?).ok()?;
        if !role_ok(role) || pid == 0 {
            return None;
        }
        let text = |k: &str| v[k].as_str().unwrap_or("").to_owned();
        Some(Self {
            role: role.into(),
            home: text("home").into(),
            pid,
            create_time: v["createTime"]
                .as_f64()
                .filter(|n| n.is_finite() && *n > 0.0),
            start_time: v["startTime"].as_u64().filter(|n| *n > 0),
            boot_epoch: text("bootEpoch"),
            host: text("host"),
            port: v["port"]
                .as_u64()
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p != 0),
            protocol_version: v["protocolVersion"].as_u64().unwrap_or(0),
            profiles: v["profiles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p.as_str().map(str::to_owned))
                .collect(),
            updated_at: text("updatedAt"),
        })
    }
    pub fn to_json(&self) -> Value {
        json!({"role":self.role,"home":self.home,"pid":self.pid,"createTime":self.create_time,
            "startTime":self.start_time,"bootEpoch":self.boot_epoch,"host":self.host,"port":self.port,
            "protocolVersion":self.protocol_version,"profiles":self.profiles,"updatedAt":self.updated_at})
    }
    pub fn topology_record(&self) -> host_topology::HostRecord {
        host_topology::HostRecord {
            pid: self.pid,
            created_at: self.create_time,
            profiles: self.profiles.clone(),
            home: self.home.clone(),
        }
    }
    pub fn dial_host(&self) -> &str {
        match self.host.as_str() {
            "" | "0.0.0.0" | "::" | "*" => "127.0.0.1",
            v => v,
        }
    }
}
#[derive(Default)]
pub struct Observation {
    pub pid: u32,
    pub alive: Option<bool>,
    pub start_time: Option<u64>,
    pub create_time: Option<f64>,
    pub boot_epoch: String,
    pub boot_time: Option<f64>,
    pub locked: Option<bool>,
    pub private_owner: bool,
}
pub fn incarnation_matches(r: &HostRecord, obs: &Observation) -> Option<bool> {
    if !obs.private_owner || obs.pid != r.pid {
        return None;
    }
    if !r.boot_epoch.is_empty() {
        if obs.boot_epoch.is_empty() {
            return None;
        }
        if r.boot_epoch != obs.boot_epoch {
            return Some(false);
        }
    }
    if r.start_time.is_none() && r.create_time.is_none() {
        return Some(false);
    }
    if !obs.alive? {
        return Some(false);
    }
    if let Some(start) = r.start_time {
        if start != obs.start_time? {
            return Some(false);
        }
    } else if !start_times_agree(r.create_time?, obs.create_time?) {
        return Some(false);
    }
    if r.role == ROLE_GATEWAY
        && r.boot_epoch.is_empty()
        && r.create_time
            .zip(obs.boot_time)
            .is_some_and(|(c, b)| c < b - 120.0)
    {
        return obs.locked;
    }
    Some(true)
}
pub fn record_is_stale(record: Option<&HostRecord>, obs: &Observation) -> bool {
    record.is_none_or(|r| {
        r.protocol_version != HOST_PROTOCOL_VERSION || incarnation_matches(r, obs) == Some(false)
    })
}
pub fn record_names_live_owner(record: &HostRecord, obs: &Observation) -> bool {
    record.protocol_version == HOST_PROTOCOL_VERSION
        && incarnation_matches(record, obs) == Some(true)
        && obs.locked == Some(true)
}
/// A lease is bound to one OS user, private state directory, role, and lock incarnation.
/// All mutations must compare the lease inside the storage transaction.
pub trait HostLease {
    fn role(&self) -> &str;
    fn owns_lock(&self) -> bool;
    fn publish_private(&mut self, record: Value) -> Result<(), String>;
    fn remove_if_unchanged(&mut self, expected: &Value) -> Result<bool, String>;
}
pub fn publish_record(
    lease: &mut impl HostLease,
    r: &HostRecord,
    obs: &Observation,
) -> Result<(), String> {
    if !lease.owns_lock()
        || !role_ok(&r.role)
        || lease.role() != r.role
        || !r.home.is_absolute()
        || !record_names_live_owner(r, obs)
    {
        return Err("Unverified host ownership".into());
    }
    lease.publish_private(r.to_json())
}
pub fn discard_dead_record(
    lease: &mut impl HostLease,
    value: &Value,
    obs: &Observation,
) -> Result<bool, String> {
    let Some(r) = HostRecord::from_json(value) else {
        return Ok(false);
    };
    if lease.role() != r.role
        || !lease.owns_lock()
        || !obs.private_owner
        || incarnation_matches(&r, obs) != Some(false)
    {
        return Ok(false);
    }
    lease.remove_if_unchanged(value)
}

crate::native::records::labels! {
    pub enum HostLockOutcome {
        Acquired => "acquired",
        HeldByOther => "held-by-other",
        CouldNotOpen => "could-not-open",
    }
}

crate::native::inputs::fields! {
    Payload {
        boot_epoch ["bootEpoch"] || "",
        create_time ["createTime"],
        home || "",
        host || "",
        pid,
        port,
        profiles,
        protocol_version ["protocolVersion"],
        role,
        start_time ["startTime"],
        updated_at ["updatedAt"] || "",
    }
}

pub const LEGACY_BOOT_SLACK_S: f64 = 120.0;
