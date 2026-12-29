//! Direct Modal snapshot metadata. The host performs profile-scoped atomic writes.
use super::{process_registry::RegistryResult, remote_common::*};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const SNAPSHOT_TIMEOUT_SECONDS: u64 = 60;
pub const STDIN_CHUNK_BYTES: usize = 1024 * 1024;
pub const APP_NAME: &str = "amateras-agent";
pub type ModalEnvironment = RemoteEnvironment<ModalConfig>;
pub fn snapshot_store(home: &Path) -> PathBuf {
    home.join("modal_snapshots.json")
}
pub fn get_snapshot_restore_candidate<'a>(store: &'a Value, task: &str) -> Option<(&'a str, bool)> {
    if !valid_id(task) {
        return None;
    }
    let map = store.as_object()?;
    let direct = format!("direct:{task}");
    for (key, legacy) in [(direct.as_str(), false), (task, true)] {
        if let Some(id) = map
            .get(key)
            .and_then(Value::as_str)
            .filter(|id| valid_id(id))
        {
            return Some((id, legacy));
        }
    }
    None
}
pub fn store_direct_snapshot(store: &mut Value, task: &str, id: &str) -> RegistryResult<()> {
    if !valid_id(task) || !valid_id(id) {
        return Err("invalid Modal snapshot key");
    }
    let map = store
        .as_object_mut()
        .ok_or("invalid Modal snapshot index")?;
    map.insert(format!("direct:{task}"), Value::from(id));
    map.remove(task);
    Ok(())
}
pub fn delete_direct_snapshot(store: &mut Value, task: &str, expected: Option<&str>) -> bool {
    if !valid_id(task) {
        return false;
    }
    let Some(map) = store.as_object_mut() else {
        return false;
    };
    let mut removed = false;
    for key in [format!("direct:{task}"), task.to_owned()] {
        if map
            .get(&key)
            .and_then(Value::as_str)
            .is_some_and(|id| expected.is_none_or(|s| s == id))
        {
            map.remove(&key);
            removed = true;
        }
    }
    removed
}
pub struct ModalConfig {
    pub image: String,
    pub task_id: String,
    pub timeout: u64,
    pub sandbox_timeout: u64,
    pub cwd: String,
    pub persistent: bool,
}
pub enum Image<'a> {
    Snapshot(&'a str),
    Registry(&'a str),
}
impl ModalConfig {
    pub fn new(image: &str) -> Self {
        Self {
            image: image.into(),
            task_id: "default".into(),
            timeout: 60,
            sandbox_timeout: 3600,
            cwd: "/root".into(),
            persistent: true,
        }
    }
    pub fn source<'a>(&'a self, store: &'a Value) -> RegistryResult<Image<'a>> {
        self.validate()?;
        if let Some((id, _)) =
            get_snapshot_restore_candidate(store, &self.task_id).filter(|_| self.persistent)
        {
            return Ok(Image::Snapshot(id));
        }
        if self.image.starts_with("im-") {
            Ok(Image::Snapshot(&self.image))
        } else {
            Ok(Image::Registry(&self.image))
        }
    }
}
impl RemoteConfig for ModalConfig {
    fn backend(&self) -> Backend {
        Backend::Modal
    }
    fn task(&self) -> &str {
        &self.task_id
    }
    fn cwd(&self) -> &str {
        &self.cwd
    }
    fn timeout(&self) -> u64 {
        self.timeout
    }
    fn validate(&self) -> RegistryResult<()> {
        if self.sandbox_timeout == 0
            || !valid_image(&self.image)
            || self.image.starts_with("im-") && (!valid_id(&self.image) || self.image.len() == 3)
        {
            return Err("invalid Modal image or sandbox timeout");
        }
        Ok(())
    }
    fn release(&self) -> Release {
        Release::Terminate
    }
    fn snapshot(&self) -> bool {
        self.persistent
    }
}
