//! Installation-scoped durable gateway pause records. Recovery never launches a service here.
use super::{
    update_cmd_pause_gate::{PauseRecord, Token, TreeState},
    update_lock::{incarnation_live, Identity, LockHost},
};
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const RECORD_STEM: &str = ".amateras-update-paused-gateways";
pub const MUTEX_NAME: &str = ".amateras-update-paused-gateways.lock";

pub fn record_path(home: &Path, root: &Path) -> PathBuf {
    let mut key = root.to_string_lossy().into_owned();
    if cfg!(windows) {
        key = key.replace('/', "\\").to_lowercase();
    }
    let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
    home.join(format!("{RECORD_STEM}.{}.json", &digest[..12]))
}

pub fn identity(id: Identity) -> Value {
    json!({"pid":id.pid,"ct":id.ct.map(|t| format!("ct:{t:.3}"))})
}

pub fn read(path: &Path) -> io::Result<Option<Value>> {
    if path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let raw = match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    let v: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
    if !v["token"].is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(v))
}

fn append_unique(token: &mut Value, key: &str, value: Value) -> io::Result<()> {
    if token.get(key).is_none() {
        token[key] = json!([]);
    }
    let list = token[key]
        .as_array_mut()
        .ok_or(io::ErrorKind::InvalidData)?;
    if !list.contains(&value) {
        list.push(value);
    }
    Ok(())
}

pub fn merge_into(token: &mut Value, old: &Value) -> io::Result<()> {
    if !token.is_object() || !old.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    token["resume_needed"] = json!(true);
    for key in ["profiles", "identities", "stop_markers"] {
        if token.get(key).is_none() {
            token[key] = json!({});
        }
        let dest = token[key]
            .as_object_mut()
            .ok_or(io::ErrorKind::InvalidData)?;
        for (name, v) in old[key].as_object().into_iter().flatten() {
            dest.entry(name.clone()).or_insert_with(|| v.clone());
        }
    }
    for key in [
        "baselines",
        "absorbed",
        "unmapped",
        "unmapped_pids",
        "stop_requested",
        "stop_sent",
        "stop_prepared",
        "services",
        "posix_units",
        "cold_start_profiles",
    ] {
        if !old[key].is_null() && !old[key].is_array() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        for v in old[key].as_array().into_iter().flatten() {
            if key == "stop_prepared" {
                let pid = v.as_str().ok_or(io::ErrorKind::InvalidData)?;
                if token["identities"][pid] != old["identities"][pid] {
                    continue;
                }
            }
            append_unique(token, key, v.clone())?;
        }
    }
    if old["pause_id"].is_string() {
        append_unique(token, "absorbed", old["pause_id"].clone())?;
    }
    if old["cold_start_if_installed"] == true {
        token["cold_start_if_installed"] = json!(true);
    }
    Ok(())
}

pub fn retry_delay(attempts: u64) -> u64 {
    (60u64 << attempts.saturating_sub(1).min(6)).min(3600)
}

pub trait TreeHost: LockHost {
    fn tree_state(&self, root: &Path) -> Option<TreeState>;
    fn torn_by_move(&self, before: &TreeState, after: &TreeState) -> Option<Vec<String>>;
}

pub struct Journal<'a, H> {
    pub host: &'a H,
    pub home: &'a Path,
    pub root: &'a Path,
    pub token: Value,
}

impl<H: TreeHost> Journal<'_, H> {
    fn lock(&self) -> io::Result<H::Guard> {
        self.host
            .exclusive(&self.home.join(MUTEX_NAME), Duration::from_secs(10))
    }

    fn store(&mut self, mut next: Value, adopt: bool) -> io::Result<()> {
        if next["pause_id"].as_str().is_none_or(|s| s.is_empty()) || self.host.current().pid == 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let _lock = self.lock()?;
        let path = record_path(self.home, self.root);
        let owner = identity(self.host.current());
        if let Some(doc) = read(&path)? {
            if doc["install_root"] != json!(self.root) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if doc["owner"] != owner || doc["token"]["pause_id"] != next["pause_id"] {
                let pid = doc["owner"]["pid"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or(io::ErrorKind::InvalidData)?;
                let ct = doc["owner"]["ct"]
                    .as_str()
                    .and_then(|s| s.strip_prefix("ct:"))
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|v| v.is_finite());
                if !adopt
                    || incarnation_live(
                        Identity { pid, ct },
                        self.host.current(),
                        self.host.observe(pid),
                    ) != Some(false)
                {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                merge_into(&mut next, &doc["token"])?;
            }
        }
        let mut persisted = next.clone();
        let fields = persisted
            .as_object_mut()
            .ok_or(io::ErrorKind::InvalidData)?;
        for field in [
            "swap_committed",
            "pre_update_runtime",
            "kept_isolated_owners",
            "kept_live_isolated",
            "listener_switch_results",
            "target_root",
        ] {
            fields.remove(field);
        }
        let doc = json!({"schema":1,"owner":owner,"install_root":self.root,"token":persisted});
        atomic_json_write_with(
            &path,
            &doc,
            &WriteOptions {
                create_mode: Some(0o600),
                mode: Some(0o600),
                fsync_dir: true,
                ..Default::default()
            },
            false,
            true,
        )?;
        self.token = next;
        Ok(())
    }

    pub fn write(&mut self) -> io::Result<()> {
        self.store(self.token.clone(), false)
    }
    pub fn adopt_orphan(&mut self) -> io::Result<()> {
        self.store(self.token.clone(), true)
    }

    pub fn mark_stop_requested(&mut self, pids: &BTreeSet<u32>) -> io::Result<()> {
        let mut next = self.token.clone();
        if !next.is_object() || pids.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        next["stopper_pid"] = json!(self.host.current().pid);
        for pid in pids {
            append_unique(&mut next, "stop_requested", json!(pid.to_string()))?;
        }
        if next.get("stop_sent").is_none() {
            next["stop_sent"] = json!([]);
        }
        self.store(next, false)
    }

    fn advance(&mut self, pid: u32, field: &str) -> io::Result<()> {
        let id = json!(pid.to_string());
        if !self.token["stop_requested"]
            .as_array()
            .is_some_and(|v| v.contains(&id))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut next = self.token.clone();
        append_unique(&mut next, field, id)?;
        self.store(next, false)
    }

    pub fn mark_stop_prepared(&mut self, pid: u32) -> io::Result<()> {
        self.advance(pid, "stop_prepared")
    }
    pub fn mark_stop_sent(&mut self, pid: u32) -> io::Result<()> {
        self.advance(pid, "stop_sent")
    }

    pub fn discharge(&self) -> io::Result<()> {
        let _lock = self.lock()?;
        let path = record_path(self.home, self.root);
        if let Some(doc) = read(&path)? {
            if doc["owner"] != identity(self.host.current())
                || doc["install_root"] != json!(self.root)
                || doc["token"]["pause_id"] != self.token["pause_id"]
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

impl<H: TreeHost> PauseRecord for Journal<'_, H> {
    fn tree_state(&mut self) -> Option<TreeState> {
        self.host.tree_state(self.root)
    }
    fn torn_by_move(&self, before: &TreeState, after: &TreeState) -> Option<Vec<String>> {
        self.host.torn_by_move(before, after)
    }
    fn write_resume_needed(&mut self, token: &Token) -> Result<(), String> {
        if !self.token.is_object() || self.token["pause_id"] != token.pause_id {
            return Err("pause record does not match".into());
        }
        let mut next = self.token.clone();
        next["resume_needed"] = json!(true);
        next["baselines"] = Value::Array(token.baselines.iter().map(|b| json!({
            "pause_id":b.pause_id,"pre_sha":b.before.pre_sha,"dirty_at_pause":b.before.dirty_at_pause,
            "fingerprint":b.before.fingerprint,"move_targets":b.move_targets,
            "move_paths":b.move_paths,"landed":b.landed
        })).collect());
        self.store(next, false).map_err(|e| e.to_string())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_DISABLE_LAZY_INSTALLS",
        InputType::Flag,
        None,
    )]
};

crate::native::failure::named! {
    RecordConflict: ["OSError", "Exception"],
    RecordBusy: ["OSError", "Exception"],
    RetiredUnknown: ["OSError", "Exception"],
    RecordUnknown: ["OSError", "Exception"],
}

crate::native::inputs::fields! {
    Body {
        claimer,
        install_root,
        owner,
        rev || 0,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        ct,
        domain,
        home,
        isolated_owner ["_isolated_owner"],
        label,
        pid,
        scope,
        unit,
    }
    State {
        next_at || 0,
    }
}

pub const MUTEX_WAIT_S: f64 = 10.0;
pub const MAX_MOVE_TARGETS: usize = 16;
pub const RELAUNCH_RETRY_BASE_S: f64 = 60.0;
pub const RELAUNCH_RETRY_MAX_S: f64 = 3600.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        install_root,
        owner,
    }
}

crate::native::inputs::required! {
    Adopted {
        attested_generation,
        platform,
        stop_prepared,
    }
    Draining {
        posix_units,
        profiles,
        unmapped,
    }
    Existing {
        owner,
    }
    Found {
        pre_sha,
    }
    Held {
        posix_units,
        profiles,
        unmapped,
    }
    Intended {
        identities,
        profiles,
    }
    Marker {
        stopper_pid,
        target_pid,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Adopted {
        attested_generation ["attested_generation"],
        stop_requested ["stop_requested"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        scope_or_domain ["scope", "domain"],
        unit_or_label ["unit", "label"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Adopted {
        absorbed || [],
        baselines,
        cold_start_if_installed,
        cold_start_profiles || {},
        identities || {},
        pause_id,
        platform,
        posix_units,
        service_profiles || {},
        services,
        stop_prepared,
        stop_requested,
        stop_sent,
        unmapped,
    }
    Baseline {
        dirty_at_pause || [],
        dirty_digests,
        landed || {},
        move_paths,
        pause_id,
    }
    Draining {
        unmapped || [],
    }
    Found {
        pre_sha,
    }
    Ident {
        ct || null,
        pid || 0,
    }
    Marker {
        accepted,
        stopper_pid,
        target_start_time,
        written_at || "",
    }
}

crate::native::inputs::assign! {
    Baseline {
        set_move_targets ["move_targets"],
    }
    Body {
        set_claimer ["claimer"],
        set_rev ["rev"],
    }
    Draining {
        set_identities ["identities"],
    }
}

crate::native::inputs::checks! {
    Adopted {
        has_cold_start_if_installed ["cold_start_if_installed"] truthy,
        has_platform ["platform"] truthy,
        has_stop_prepared ["stop_prepared"] truthy,
    }
    Draining {
        has_posix_units ["posix_units"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_does_not_apply_a_prepared_stop_to_a_recycled_pid() {
        let mut token = json!({"pause_id":"new","identities":{"42":50}});
        let old = json!({"pause_id":"old","identities":{"42":12},"stop_prepared":["42"]});
        merge_into(&mut token, &old).unwrap();
        merge_into(&mut token, &old).unwrap();
        assert!(token["stop_prepared"].is_null());
        assert_eq!(token["absorbed"], json!(["old"]));
        assert_eq!(retry_delay(1), 60);
        assert_eq!(retry_delay(100), 3600);
    }

    #[test]
    fn records_are_install_scoped() {
        assert_ne!(
            record_path(Path::new("home"), Path::new("a")),
            record_path(Path::new("home"), Path::new("b"))
        );
    }
}
