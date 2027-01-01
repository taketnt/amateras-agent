//! Profile reservations over host-supplied exclusive OS locks. No stale lock is unlinked here.
use super::status::{pid_from_record, read_json_file};
use crate::persistence::core::admin::BROWSE_RECONCILE_PURPOSE;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Seek, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
pub fn canonical_home(home: &Path) -> io::Result<PathBuf> {
    let home = home.canonicalize()?;
    if !home.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(home)
}
/// Lock providers must open without following links, acquire a nonblocking
/// exclusive lock and keep it on this file until the last guard drops.
pub trait LockProvider {
    fn acquire(&self, path: &Path) -> io::Result<File>;
    fn held_elsewhere(&self, path: &Path) -> io::Result<bool>;
    fn verify_owner_and_identity(&self, path: &Path, file: &File) -> io::Result<()>;
}
pub fn tighten_lock_mode(path: &Path, file: &File) -> io::Result<()> {
    let m = file.metadata()?;
    let named = path.symlink_metadata()?;
    if !m.is_file() || !named.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if m.nlink() != 1 || m.dev() != named.dev() || m.ino() != named.ino() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if m.mode() & 0o077 != 0 {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?
        }
    }
    Ok(())
}
pub struct WriterLease {
    _handles: Vec<Arc<File>>,
}
#[derive(Default)]
pub struct ProfileOwnership {
    handles: BTreeMap<PathBuf, Arc<File>>,
}
impl ProfileOwnership {
    pub fn homes(&self) -> impl Iterator<Item = &Path> {
        self.handles.keys().map(PathBuf::as_path)
    }
    pub fn owns(&self, home: &Path) -> bool {
        canonical_home(home).is_ok_and(|p| self.handles.contains_key(&p))
    }
    pub fn reserve(
        &mut self,
        provider: &impl LockProvider,
        homes: &[PathBuf],
        record: &Value,
        purpose: Option<&str>,
    ) -> io::Result<()> {
        self.reserve_checked(provider, homes, record, purpose, || false)
    }
    fn reserve_checked(
        &mut self,
        provider: &impl LockProvider,
        homes: &[PathBuf],
        record: &Value,
        purpose: Option<&str>,
        cancel: impl Fn() -> bool,
    ) -> io::Result<()> {
        if pid_from_record(record) != Some(std::process::id())
            || purpose.is_some_and(|v| v.trim().is_empty())
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let ordered = homes
            .iter()
            .map(|p| canonical_home(p))
            .collect::<io::Result<BTreeSet<_>>>()?;
        let mut staged = BTreeMap::new();
        for home in ordered {
            if cancel() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let path = home.join("gateway.lock");
            if let Some(file) = self.handles.get(&home) {
                provider.verify_owner_and_identity(&path, file)?;
                continue;
            }
            let mut file = provider.acquire(&path)?;
            provider.verify_owner_and_identity(&path, &file)?;
            tighten_lock_mode(&path, &file)?;
            let mut data = json!({"pid":std::process::id(),"amateras_home":home});
            for field in ["kind", "start_time", "pidns", "profile", "instance_id"] {
                if let Some(value) = record.get(field) {
                    data[field] = value.clone()
                }
            }
            if let Some(name) = purpose {
                data["purpose"] = json!(name)
            }
            file.rewind()?;
            file.set_len(0)?;
            file.write_all(data.to_string().as_bytes())?;
            file.flush()?;
            file.sync_all()?;
            provider.verify_owner_and_identity(&path, &file)?;
            staged.insert(home, Arc::new(file));
        }
        if cancel() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.handles.append(&mut staged);
        Ok(())
    }
    pub fn reserve_waiting_out_transient_holders(
        &mut self,
        provider: &impl LockProvider,
        homes: &[PathBuf],
        record: &Value,
        (deadline, cancel): (Instant, impl Fn() -> bool),
        mut wait: impl FnMut(Duration),
        live: impl Fn(&Value) -> Option<u32>,
    ) -> io::Result<()> {
        loop {
            let error = match self.reserve_checked(provider, homes, record, None, &cancel) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => e,
                Err(e) => return Err(e),
            };
            if cancel() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let mut transient = false;
            for home in homes {
                let path = canonical_home(home)?.join("gateway.lock");
                if self.owns(home) || !provider.held_elsewhere(&path)? {
                    continue;
                }
                if let Some(owner) = read_json_file(&path, false) {
                    if live(&owner).is_some_and(|pid| pid != std::process::id())
                        && owner["purpose"] != BROWSE_RECONCILE_PURPOSE
                    {
                        return Err(error);
                    }
                }
                transient = true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(error);
            }
            wait(remaining.min(Duration::from_millis(if transient { 100 } else { 15 })));
        }
    }
    /// Pass this guard to the writer. Its locks survive even if the runner is dropped.
    pub fn writer_lease(&self) -> WriterLease {
        WriterLease {
            _handles: self.handles.values().cloned().collect(),
        }
    }
    pub fn release(&mut self, home: &Path) -> io::Result<bool> {
        let key = canonical_home(home)?;
        if self
            .handles
            .get(&key)
            .is_some_and(|f| Arc::strong_count(f) > 1)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(self.handles.remove(&key).is_some())
    }
    pub fn close(&mut self) -> bool {
        if self.handles.values().any(|f| Arc::strong_count(f) > 1) {
            return false;
        }
        self.handles.clear();
        true
    }
    pub fn runtime_lock_held_elsewhere(&self, provider: &impl LockProvider, home: &Path) -> bool {
        let Ok(home) = canonical_home(home) else {
            return true;
        };
        if self.handles.contains_key(&home) {
            return false;
        }
        let path = home.join("gateway.lock");
        !path.is_file() || provider.held_elsewhere(&path).unwrap_or(true)
    }
}
pub fn live_runtime_owner(home: &Path, live: impl Fn(&Value) -> Option<u32>) -> Option<u32> {
    let home = canonical_home(home).ok()?;
    let record = read_json_file(&home.join("gateway.lock"), false);
    let holder = record.as_ref().and_then(&live);
    if holder.is_some()
        && record
            .as_ref()
            .is_some_and(|r| r["purpose"].as_str().is_some_and(|s| !s.is_empty()))
    {
        return None;
    }
    read_json_file(&home.join("gateway.pid"), true)
        .as_ref()
        .and_then(live)
        .or(holder)
}
pub fn exclusive_maintenance<T>(
    provider: &impl LockProvider,
    homes: &[PathBuf],
    record: &Value,
    purpose: &str,
    work: impl FnOnce(&ProfileOwnership) -> io::Result<T>,
) -> io::Result<T> {
    let mut owner = ProfileOwnership::default();
    owner.reserve(provider, homes, record, Some(purpose))?;
    work(&owner)
}

crate::native::failure::named! {
    OwnershipConflict: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        purpose,
    }
}

pub const PROBE_RETRY_BACKOFF_S: f64 = 0.015;
pub const TRANSIENT_HOLDER_POLL_S: f64 = 0.1;

crate::native::inputs::assign! {
    Record {
        set_purpose ["purpose"],
    }
}
