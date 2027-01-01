//! Validate a transfer before exclusive profile publication. Archive decoding is local to the host.
use super::profile_transfer::{safe_member, valid_name, FORMAT};
use super::profiles_run_elsewhere::profile_id;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path};

pub const MARKER: &str = ".transferred-by";
pub const MAX_EXPANDED_BYTES: u64 = 64 << 30;
pub const MAX_MEMBERS: usize = 500_000;
pub const MANIFEST_MAX_BYTES: usize = 1 << 20;
const FREE_MARGIN: u64 = 256 << 20;

#[derive(Default)]
pub struct Received {
    pub created: Vec<Value>,
    pub failed: Vec<Value>,
    pub messaging_off: std::collections::BTreeMap<String, Vec<String>>,
    pub routines_paused: std::collections::BTreeMap<String, usize>,
    expanded: u64,
    members: usize,
}

pub fn read_manifest(raw: &[u8]) -> Result<Value, String> {
    if raw.len() > MANIFEST_MAX_BYTES {
        return Err("manifest too large".into());
    }
    let m: Value = serde_json::from_slice(raw).map_err(|_| "invalid manifest")?;
    if m["format"] != FORMAT {
        return Err("unsupported transfer version".into());
    }
    let mut seen = BTreeSet::new();
    for p in m["profiles"].as_array().ok_or("missing profiles")? {
        let root = p["root"]
            .as_str()
            .filter(|s| profile_id(s))
            .ok_or("invalid transfer root")?;
        if !seen.insert(root) {
            return Err("duplicate root".into());
        }
    }
    Ok(m)
}

pub struct Member {
    pub name: String,
    pub size: u64,
    /// Must be false for any link, device or unsupported archive type.
    pub regular_or_directory: bool,
}

impl Received {
    pub fn reserve(&mut self, root: &str, members: &[Member], free: u64) -> Result<(), String> {
        if !profile_id(root) || members.is_empty() || members.len() > MAX_MEMBERS - self.members {
            return Err("invalid archive member count".into());
        }
        let mut seen = BTreeSet::new();
        let mut size = 0_u64;
        for m in members {
            let path = m.name.strip_suffix('/').unwrap_or(&m.name);
            if !m.regular_or_directory
                || path.split('/').next() != Some(root)
                || !safe_member(path)
                || !seen.insert(path.to_lowercase())
            {
                return Err("unsafe archive entry".into());
            }
            size = size.checked_add(m.size).ok_or("archive size overflow")?;
        }
        if size > MAX_EXPANDED_BYTES - self.expanded
            || size.checked_add(FREE_MARGIN).is_none_or(|n| n > free)
        {
            return Err("archive exceeds transfer budget".into());
        }
        self.expanded += size;
        self.members += members.len();
        Ok(())
    }
}

pub fn switch_off(cfg: &mut Value, bots: &[String]) -> Result<(), String> {
    if !cfg.is_object() {
        return Err("invalid configuration".into());
    }
    for id in bots {
        if id.is_empty() {
            return Err("unnamed platform".into());
        }
        for pointer in ["/gateway/platforms", "/gateway", ""] {
            if let Some(m) = cfg
                .pointer_mut(pointer)
                .and_then(|v| v.get_mut(id.as_str()))
                .and_then(Value::as_object_mut)
            {
                m.remove("enabled");
            }
        }
        if cfg["platforms"].is_null() {
            cfg["platforms"] = json!({});
        }
        let m = cfg["platforms"]
            .as_object_mut()
            .ok_or("invalid platforms")?;
        let block = m.entry(id.clone()).or_insert_with(|| json!({}));
        if !block.is_object() {
            return Err("invalid platform".into());
        }
        block["enabled"] = json!(false);
    }
    if let Some(gateway) = cfg["gateway"].as_object_mut() {
        gateway.remove("multiplex");
    }
    Ok(())
}

pub fn pause_routines(jobs: &mut [Value]) -> Result<usize, String> {
    if jobs.iter().any(|v| !v.is_object()) {
        return Err("invalid jobs".into());
    }
    let mut paused = 0;
    for job in jobs {
        if job["enabled"] != false
            && !matches!(
                job["state"].as_str(),
                Some("paused" | "completed" | "finished")
            )
        {
            job["enabled"] = json!(false);
            job["state"] = json!("paused");
            job["paused_reason"] = json!("Transferred profile requires review");
            job["next_run_at"] = Value::Null;
            paused += 1;
        }
    }
    Ok(paused)
}

pub fn created_by(dir: &Path, run_id: &str, entry: &Value) -> bool {
    let token = entry["token"].as_str().unwrap_or("");
    let marker = dir.join(MARKER);
    if token.is_empty()
        || !dir.symlink_metadata().is_ok_and(|s| s.is_dir())
        || !marker
            .symlink_metadata()
            .is_ok_and(|s| s.is_file() && s.len() < 1024)
        || !fs::read_to_string(marker).is_ok_and(|s| s.trim() == format!("{run_id}:{token}"))
    {
        return false;
    }
    if entry["identity"].is_null() {
        return entry["pending"] == true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        dir.metadata()
            .is_ok_and(|s| entry["identity"] == json!([s.dev(), s.ino()]))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Stage only verified entries under an exclusive creation lease. The host must
/// verify the decoded bytes, remap local paths and reject credentials or live bots.
pub trait ReceiveHost {
    type Stage;
    fn approve_new(&self, root: &str, name: &str) -> bool;
    fn inspect(&mut self, root: &str) -> Result<(Vec<Member>, u64), String>;
    fn stage(&mut self, root: &str, name: &str, members: &[Member]) -> Result<Self::Stage, String>;
    fn settings(&self, stage: &Self::Stage) -> Result<(Value, Vec<String>, Vec<Value>), String>;
    fn prepare(&self, stage: &Self::Stage, cfg: Value, jobs: Vec<Value>) -> Result<(), String>;
    fn token(&mut self) -> String;
    fn persist(&self, result: &Received) -> Result<(), String>;
    /// Atomic no-replace publication. Err must mean no directory was published.
    fn publish_new(
        &mut self,
        stage: Self::Stage,
        name: &str,
        marker: &str,
    ) -> Result<Value, String>;
}

pub fn receive_profiles(
    host: &mut impl ReceiveHost,
    raw: &[u8],
    wanted: &[(String, String)],
    run_id: &str,
    result: &mut Received,
) -> Result<(), String> {
    let m = read_manifest(raw)?;
    let rows = m["profiles"].as_array().ok_or("missing profiles")?;
    for (root, name) in wanted {
        let mut receive = || -> Result<(), String> {
            let canon = valid_name(name).ok_or("invalid profile name")?;
            if !rows
                .iter()
                .any(|r| r["root"].as_str() == Some(root.as_str()))
                || !host.approve_new(root, &canon)
            {
                return Err("unknown profile or transfer declined".into());
            }
            let (members, free) = host.inspect(root)?;
            result.reserve(root, &members, free)?;
            let staged = host.stage(root, &canon, &members)?;
            let (mut config, bots, mut jobs) = host.settings(&staged)?;
            switch_off(&mut config, &bots)?;
            let paused = pause_routines(&mut jobs)?;
            host.prepare(&staged, config, jobs)?;
            let token = host.token();
            if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("invalid marker".into());
            }
            let index = result.created.len();
            result.created.push(
                json!({"root":root,"name":canon,"token":token,"pending":true,"identity":null}),
            );
            let published = host
                .persist(result)
                .and_then(|_| host.publish_new(staged, &canon, &format!("{run_id}:{token}")));
            match published {
                Ok(identity) => {
                    result.created[index]["identity"] = identity;
                    result.created[index]
                        .as_object_mut()
                        .unwrap()
                        .remove("pending");
                }
                Err(e) => {
                    result.created.pop();
                    return Err(e);
                }
            }
            if !bots.is_empty() {
                result.messaging_off.insert(canon.clone(), bots);
            }
            if paused != 0 {
                result.routines_paused.insert(canon, paused);
            }
            Ok(())
        };
        if receive().is_err() {
            result
                .failed
                .push(json!({"root":root,"name":name,"error":"profile not published"}));
        }
        host.persist(result)?;
    }
    Ok(())
}

crate::native::failure::named! {
    NameTaken: ["ValueError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        homes,
        name,
        root,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        profiles,
    }
}

crate::native::inputs::required! {
    Out {
        platforms,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        identity,
    }
    Out {
        platforms,
    }
}

crate::native::inputs::edits! {
    Block {
        pop_enabled remove ["enabled"] => null,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_identity ["identity"],
    }
    Out {
        set_platforms ["platforms"] => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_budget_overflow() {
        let mut received = Received::default();
        let member = |path: &str, size| Member {
            name: path.into(),
            size,
            regular_or_directory: true,
        };
        assert!(received
            .reserve("a", &[member("a/../x", 0)], u64::MAX)
            .is_err());
        assert!(received
            .reserve("a", &[member("a/x", u64::MAX)], u64::MAX)
            .is_err());
        assert!(received
            .reserve("a", &[member("a/x", 1)], FREE_MARGIN + 1)
            .is_ok());
    }

    #[test]
    fn disables_imported_jobs_and_platforms() {
        let mut cfg = json!({"platforms":{"slack":{"enabled":true}}});
        switch_off(&mut cfg, &["slack".into()]).unwrap();
        assert_eq!(cfg["platforms"]["slack"]["enabled"], false);
        let mut jobs = [json!({"enabled":true})];
        assert_eq!(pause_routines(&mut jobs).unwrap(), 1);
        assert_eq!(jobs[0]["state"], "paused");
    }
}
