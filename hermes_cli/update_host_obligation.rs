//! Checkout-scoped restart obligation. The host supplies its exclusive cross-process lease.
use crate::utils::files::{atomic_write, WriteOptions};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub const HOST_OBLIGATION_NAME: &str = "host-update-restart.json";
pub const PROFILE_MARKER_NAME: &str = "fleet_restart_pending";

pub fn host_obligation_path(state: &Path, install: &Path) -> io::Result<PathBuf> {
    let root = install.canonicalize()?;
    let path = root.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    let normalized = if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_owned()
    };
    let digest = format!("{:x}", Sha256::digest(normalized.as_bytes()));
    Ok(state.join(format!("host-update-restart-{}.json", &digest[..16])))
}

pub fn owed_path(path: &Path) -> PathBuf {
    let legacy = path.with_file_name(HOST_OBLIGATION_NAME);
    if matches!(path.try_exists(), Ok(false)) && legacy.exists() {
        legacy
    } else {
        path.to_owned()
    }
}

pub fn host_obligation_present(path: &Path) -> bool {
    let p = owed_path(path);
    p.is_symlink() || p.try_exists().unwrap_or(true)
}

fn parse(bytes: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(bytes)
        .ok()?
        .trim_start_matches('\u{feff}');
    let data: Value = serde_json::from_str(text).ok()?;
    (data["version"] == 1).then_some(data)
}

pub fn read_host_obligation(path: &Path) -> Option<Value> {
    let path = owed_path(path);
    if path.is_symlink() {
        return None;
    }
    parse(&fs::read(path).ok()?)
}

pub fn host_restart_already_completed(path: &Path, sha: &str) -> bool {
    !sha.is_empty() && read_host_obligation(path).is_some_and(|r| r["restarted"]["sha"] == sha)
}

pub fn obligation_fields(path: &Path) -> Option<BTreeMap<String, String>> {
    let record = read_host_obligation(path)?;
    let mut fields = BTreeMap::from([(
        "expected_sha".into(),
        record["expected_sha"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    )]);
    if !record["inventory"].is_null() {
        fields.insert("inventory".into(), record["inventory"].to_string());
    }
    Some(fields)
}

pub trait RecordHost {
    type Lease;
    fn exclusive(&self, path: &Path) -> io::Result<Self::Lease>;
    fn now(&self) -> f64;
    fn encode_base64(&self, data: &[u8]) -> String;
    fn decode_base64_strict(&self, data: &str) -> io::Result<Vec<u8>>;
}

fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let options = WriteOptions {
        mode: Some(0o600),
        fsync_dir: true,
        ..Default::default()
    };
    atomic_write(path, &options, |file| file.write_all(bytes))
}

fn owners(record: &Value) -> Vec<String> {
    record["owners"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

pub struct Arm<'a> {
    pub sha: &'a str,
    pub profile: &'a str,
    pub owner: &'a str,
    pub runtimes: Option<&'a [Value]>,
}

pub fn write_host_obligation(host: &impl RecordHost, path: &Path, arm: &Arm<'_>) -> io::Result<()> {
    let _lease = host.exclusive(path)?;
    if path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let raw = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let old = raw.as_deref().and_then(parse).unwrap_or(Value::Null);
    let mut prior = owners(&old);
    let same = !arm.sha.is_empty() && old["expected_sha"] == arm.sha;
    let mut next = if same {
        old.clone()
    } else {
        json!({"version":1,"started":host.now(),"pid":std::process::id(),
            "armed_by_profile":arm.profile,"expected_sha":arm.sha})
    };
    if !arm.owner.is_empty() {
        let shared = prior.iter().any(|o| o == arm.owner);
        let found = if shared {
            let mut remaining = prior.clone();
            remaining.retain(|v| v != arm.owner);
            if remaining.is_empty() {
                old["found"].clone()
            } else {
                let mut baseline = old.clone();
                baseline["owners"] = json!(remaining);
                json!(host.encode_base64(&serde_json::to_vec_pretty(&baseline)?))
            }
        } else {
            json!(raw.as_deref().map(|bytes| host.encode_base64(bytes)))
        };
        if !same || prior.is_empty() {
            next["found"] = found;
        }
        if !same {
            prior.clear();
        }
        if !prior.iter().any(|v| v == arm.owner) {
            prior.push(arm.owner.into());
        }
        next["owners"] = json!(prior);
    }
    if let Some(rows) = arm.runtimes {
        next["inventory"] = json!({"version":1,"runtimes":rows});
    }
    save(path, &serde_json::to_vec_pretty(&next)?)
}

pub fn arm_host_obligation(
    host: &impl RecordHost,
    path: &Path,
    marker: &Path,
    arm: &Arm<'_>,
    named_profiles: Option<bool>,
) -> io::Result<bool> {
    if arm.sha.contains(['\r', '\n']) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if write_host_obligation(host, path, arm).is_ok() {
        return Ok(true);
    }
    let _lease = host.exclusive(marker)?;
    let mut data = format!("started={}\npid={}\n", host.now(), std::process::id());
    if !arm.sha.is_empty() {
        data.push_str(&format!("expected_sha={}\n", arm.sha));
    }
    if let Some(rows) = arm.runtimes {
        data.push_str(&format!(
            "inventory={}\n",
            json!({"version":1,"runtimes":rows})
        ));
    }
    save(marker, data.as_bytes())?;
    Ok(named_profiles == Some(false))
}

pub fn release_host_obligation(host: &impl RecordHost, path: &Path, owner: &str) -> io::Result<()> {
    let _lease = host.exclusive(path)?;
    if path.is_symlink() || !path.try_exists()? || owner.is_empty() {
        return Ok(());
    }
    let mut data = parse(&fs::read(path)?).ok_or(io::ErrorKind::InvalidData)?;
    let mut remaining = owners(&data);
    if !remaining.iter().any(|o| o == owner) {
        return Ok(());
    }
    remaining.retain(|o| o != owner);
    if !remaining.is_empty() {
        data["owners"] = json!(remaining);
        return save(path, &serde_json::to_vec_pretty(&data)?);
    }
    match data.get("found") {
        Some(Value::Null) => fs::remove_file(path),
        Some(Value::String(encoded)) => save(path, &host.decode_base64_strict(encoded)?),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

pub fn mark_host_restart_completed(
    host: &impl RecordHost,
    path: &Path,
    sha: &str,
) -> io::Result<()> {
    let _lease = host.exclusive(path)?;
    let mut record = read_host_obligation(path).ok_or(io::ErrorKind::InvalidData)?;
    let expected = record["expected_sha"].as_str().unwrap_or_default();
    if sha.is_empty() || (!expected.is_empty() && expected != sha) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    record["restarted"] = json!({"sha":sha,"pid":std::process::id(),"at":host.now()});
    save(&owed_path(path), &serde_json::to_vec_pretty(&record)?)
}

pub fn collapse_units_to_host_processes(
    units: &[String],
    main_pid: impl Fn(&str) -> Option<u32>,
) -> (Vec<String>, BTreeMap<String, String>) {
    let mut restart = Vec::new();
    let mut covered = BTreeMap::new();
    let mut owners = BTreeMap::<u32, String>::new();
    for unit in units {
        if let Some(pid) = main_pid(unit).filter(|n| *n > 0) {
            if let Some(first) = owners.get(&pid) {
                covered.insert(unit.clone(), first.clone());
                continue;
            }
            owners.insert(pid, unit.clone());
        }
        restart.push(unit.clone());
    }
    (restart, covered)
}

crate::native::inputs::fields! {
    Payload {
        version,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        expected_sha || "",
        found,
        inventory,
        owners,
        restarted,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        expected_sha,
        inventory,
    }
}

crate::native::inputs::required! {
    Record {
        found,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Restarted {
        sha || "",
    }
}

crate::native::inputs::assign! {
    Fields {
        set_found ["found"],
        set_inventory ["inventory"],
        set_owners ["owners"],
    }
    Payload {
        set_found ["found"],
        set_inventory ["inventory"],
        set_owners ["owners"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapse_requires_a_positive_identity() {
        let units = ["a", "b", "c", "d"].map(String::from);
        let (todo, covered) = collapse_units_to_host_processes(&units, |name| {
            matches!(name, "a" | "b").then_some(10)
        });
        assert_eq!(todo, ["a", "c", "d"]);
        assert_eq!(covered["b"], "a");
    }

    #[test]
    fn unknown_version_never_proves_completion() {
        assert!(parse(br#"{"version":2}"#).is_none());
        assert!(parse(b"{broken").is_none());
        assert!(parse(br#"{"version":1}"#).is_some());
    }
}
