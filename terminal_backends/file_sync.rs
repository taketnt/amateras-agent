//! Explicitly mapped public files only. No tar extraction, credential mounts,
//! directory inference, ambient credentials or background transfers.
use super::{config::lexical_path, docker::TerminalHost, terminal_scope::TerminalScope};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const DEFAULT_SYNC_BACK_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub fn sync_back_max_bytes(config: &Value) -> u64 {
    let v = &config["terminal"]["sync_back_max_bytes"];
    v.as_u64()
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or(DEFAULT_SYNC_BACK_MAX_BYTES)
}
pub fn nonsecret_path(path: &str) -> bool {
    if path.is_empty() || path.chars().any(char::is_control) {
        return false;
    }
    !path
        .replace('\\', "/")
        .to_ascii_lowercase()
        .split('/')
        .any(|p| {
            p == ".."
                || p.starts_with('.')
                || matches!(
                    p,
                    "id_rsa"
                        | "id_ed25519"
                        | "config.yaml"
                        | "config.json"
                        | "auth.json"
                        | "passwd"
                        | "shadow"
                )
                || [
                    "secret",
                    "credential",
                    "password",
                    "token",
                    "keyring",
                    "private_key",
                    "api_key",
                    "oauth",
                    "cookie",
                ]
                .iter()
                .any(|s| p.contains(*s))
                || [
                    ".key", ".pem", ".p12", ".pfx", ".env", ".db", ".sqlite", ".sqlite3",
                ]
                .iter()
                .any(|s| p.ends_with(*s))
        })
}
#[derive(Clone)]
pub struct SyncEntry {
    pub host_path: PathBuf,
    pub remote_path: String,
    pub upload_only: bool,
}
pub fn unique_parent_dirs(paths: &[String]) -> BTreeSet<String> {
    paths
        .iter()
        .filter_map(|s| s.rsplit_once('/').map(|(p, _)| p.to_owned()))
        .filter(|p| !p.is_empty())
        .collect()
}
fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
/// The trusted adapter must reject symlinks, resolve paths beneath the given
/// directory, enforce size limits while reading, and classify bytes as public.
/// Writes must atomically compare the old hash before replacing the file.
pub trait PublicFileHost: TerminalHost {
    fn read_public(
        &mut self,
        scope: &TerminalScope,
        root: &Path,
        relative: &Path,
        max_bytes: u64,
    ) -> Result<Vec<u8>, String>;
    fn public_payload(&self, scope: &TerminalScope, bytes: &[u8]) -> bool;
    fn upload(&mut self, scope: &TerminalScope, path: &str, bytes: &[u8]) -> Result<(), String>;
    fn replace_local(
        &mut self,
        scope: &TerminalScope,
        root: &Path,
        relative: &Path,
        previous_hash: &str,
        bytes: &[u8],
    ) -> Result<(), String>;
}
pub struct FileSyncManager {
    scope: TerminalScope,
    root: PathBuf,
    remote: String,
    limit: u64,
    last: Option<Instant>,
    pushed: BTreeMap<String, (SyncEntry, String)>,
}
impl FileSyncManager {
    pub fn new(
        scope: &TerminalScope,
        root: &Path,
        remote: &str,
        limit: u64,
    ) -> Result<Self, String> {
        if scope.bound_terminal_task().is_none_or(str::is_empty)
            || scope.owner().is_some()
            || !root.is_absolute()
            || root.parent().is_none()
            || !root.is_dir()
            || !root.canonicalize().is_ok_and(|p| p == root)
            || !remote.starts_with('/')
            || remote == "/"
            || lexical_path(remote) != remote
            || limit == 0
        {
            return Err("Invalid synchronization scope".into());
        }
        Ok(Self {
            scope: scope.clone(),
            root: root.into(),
            remote: remote.into(),
            limit,
            last: None,
            pushed: BTreeMap::new(),
        })
    }
    fn validate(&self, item: &SyncEntry) -> Result<PathBuf, String> {
        let relative = item
            .host_path
            .strip_prefix(&self.root)
            .map_err(|_| "Outside host mapping")?;
        let remote = item
            .remote_path
            .strip_prefix(&format!("{}/", self.remote))
            .ok_or("Outside remote mapping")?;
        if !relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
            || !relative.to_str().is_some_and(nonsecret_path)
            || !nonsecret_path(remote)
            || remote.contains('\\')
            || lexical_path(&item.remote_path) != item.remote_path
        {
            return Err("Invalid or protected sync path".into());
        }
        Ok(relative.into())
    }
    pub fn sync(
        &mut self,
        host: &mut impl PublicFileHost,
        entries: &[SyncEntry],
        force: bool,
    ) -> Result<usize, String> {
        if !force
            && self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return Ok(0);
        }
        let mut names = BTreeSet::new();
        let mut local = BTreeSet::new();
        for item in entries {
            if !local.insert(self.validate(item)?) || !names.insert(item.remote_path.clone()) {
                return Err("Ambiguous sync mapping".into());
            }
        }
        let mut count = 0;
        let mut remaining = self.limit;
        for item in entries {
            let path = &item.remote_path;
            let relative = self.validate(item)?;
            let mut request = json!({"host":item.host_path,"remote":path,"max_bytes":remaining,"upload_only":item.upload_only});
            if !host.approve(&self.scope, "sync.read_public", &request) {
                return Err("File read denied".into());
            }
            let bytes = host.read_public(&self.scope, &self.root, &relative, remaining)?;
            remaining = remaining
                .checked_sub(bytes.len() as u64)
                .ok_or("Sync size limit exceeded")?;
            if !host.public_payload(&self.scope, &bytes) {
                return Err("Non-public file refused".into());
            }
            let hash = digest(&bytes);
            if self.pushed.get(path).is_some_and(|(old, h)| {
                *h == hash && old.host_path == item.host_path && old.upload_only == item.upload_only
            }) {
                continue;
            }
            request["sha256"] = json!(hash);
            request["size"] = json!(bytes.len());
            if !host.approve(&self.scope, "sync.upload", &request) {
                return Err("Upload denied".into());
            }
            host.upload(&self.scope, path, &bytes)?;
            self.pushed.insert(path.clone(), (item.clone(), hash));
            count += 1;
        }
        let obsolete: Vec<_> = self
            .pushed
            .keys()
            .filter(|k| !names.contains(*k))
            .cloned()
            .collect();
        for path in obsolete {
            let params = json!({"remote":path,"if_sha256":self.pushed[&path].1});
            let reply = super::docker::approved(host, &self.scope, "sync.remove", &params)?;
            if reply["removed"] != true {
                return Err("Remote removal not confirmed".into());
            }
            self.pushed.remove(&path);
            count += 1;
        }
        self.last = Some(Instant::now());
        Ok(count)
    }
    /// Apply staged files only when explicitly mapped and unchanged locally.
    pub fn sync_back(
        &mut self,
        host: &mut impl PublicFileHost,
        staged: &BTreeMap<String, Vec<u8>>,
    ) -> Result<usize, String> {
        let mut remaining = self.limit;
        for data in staged.values() {
            remaining = remaining
                .checked_sub(data.len() as u64)
                .ok_or("Sync-back size limit exceeded")?;
        }
        let mut count = 0;
        for (remote, data) in staged {
            let Some((entry, previous)) = self.pushed.get(remote).cloned() else {
                continue;
            };
            if entry.upload_only {
                continue;
            }
            let relative = self.validate(&entry)?;
            let hash = digest(data);
            if hash == previous {
                continue;
            }
            if !host.public_payload(&self.scope, data) {
                return Err("Non-public file refused".into());
            }
            let params = json!({"remote":remote,"host":entry.host_path,"sha256":hash,"previous":previous,"size":data.len()});
            if !host.approve(&self.scope, "sync.replace_local", &params) {
                return Err("Sync-back denied".into());
            }
            host.replace_local(&self.scope, &self.root, &relative, &previous, data)?;
            self.pushed.insert(remote.clone(), (entry, hash));
            count += 1;
        }
        Ok(count)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        host_path,
    }
}

pub const SYNC_INTERVAL_SECONDS: f64 = 5.0;
pub const SYNC_BACK_MAX_RETRIES: usize = 3;
pub const SYNC_BACK_MAX_BYTES: usize = 2 * 1024 * 1024 * 1024;
pub const SYNC_BACK_STALE_SECONDS: usize = 30 * 60;

crate::native::inputs::required! {
    Entry {
        container_path,
        host_path,
        skill_path,
    }
}
