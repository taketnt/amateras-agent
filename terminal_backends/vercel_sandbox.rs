use super::{process_registry::RegistryResult, remote_common::*};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const DEFAULT_VERCEL_CWD: &str = "/vercel/sandbox";
pub const DEFAULT_VERCEL_IMAGE: &str = "vercel/sandbox/universal:latest";
pub const DEFAULT_CONTAINER_DISK_MB: u32 = 51200;
pub const RUNNING_WAIT_SECONDS: u64 = 30;
pub const STOP_TIMEOUT_SECONDS: u64 = 15;
pub const CREATE_RETRY_ATTEMPTS: u8 = 3;
pub const WRITE_RETRY_ATTEMPTS: u8 = 3;
pub type VercelSandboxEnvironment = RemoteEnvironment<VercelConfig>;
pub fn is_transient_vercel_error(status: Option<u16>, transport_error: bool) -> bool {
    match status {
        Some(code) => matches!(code, 408 | 425 | 429 | 500 | 502 | 503 | 504),
        None => transport_error,
    }
}
pub fn terminal_status(status: &str) -> bool {
    matches!(
        status.to_ascii_lowercase().as_str(),
        "aborted" | "failed" | "stopped"
    )
}
pub fn result_parts(result: &Value) -> (String, i64) {
    let output = match &result["output"] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    };
    let code = result
        .get("exit_code")
        .or_else(|| result.get("returncode"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    (output, code)
}
pub fn snapshot_store(home: &Path) -> PathBuf {
    home.join("vercel_sandbox_snapshots.json")
}
pub fn store_snapshot(store: &mut Value, task: &str, id: &str) -> RegistryResult<()> {
    if !valid_id(task) || !valid_id(id) {
        return Err("invalid Vercel snapshot key");
    }
    store
        .as_object_mut()
        .ok_or("invalid Vercel snapshot index")?
        .insert(task.into(), Value::from(id));
    Ok(())
}
pub fn delete_snapshot(store: &mut Value, task: &str, id: &str) -> bool {
    if !valid_id(task) || !valid_id(id) {
        return false;
    }
    let Some(map) = store.as_object_mut() else {
        return false;
    };
    if map.get(task).and_then(Value::as_str) != Some(id) {
        return false;
    }
    map.remove(task);
    true
}
pub fn extract_snapshot_id(snapshot: &Value) -> Option<&str> {
    ["snapshot_id", "snapshotId", "id"]
        .into_iter()
        .find_map(|k| snapshot[k].as_str().filter(|s| !s.is_empty()))
}
#[derive(Debug, PartialEq, Eq)]
pub enum Resources {
    Vcpus(u32),
    MemoryMb(u32),
    Default,
}
impl Resources {
    pub fn effective_memory_mb(&self) -> Option<u32> {
        match self {
            Self::Vcpus(n) => n.checked_mul(2048),
            Self::MemoryMb(m) => Some(*m),
            Self::Default => None,
        }
    }
}
pub fn sandbox_resources(cpu: f64, memory: u32) -> RegistryResult<Resources> {
    if !cpu.is_finite() {
        return Err("invalid Vercel CPU allocation");
    }
    Ok(if cpu > 0.0 {
        Resources::Vcpus(((cpu.min(32.0) as u32 / 2) * 2).max(1))
    } else if memory > 0 {
        Resources::MemoryMb(memory)
    } else {
        Resources::Default
    })
}
pub struct VercelConfig {
    pub runtime: Option<String>,
    pub image: String,
    pub task_id: String,
    pub cwd: String,
    pub timeout: u64,
    pub cpu: f64,
    pub memory_mb: u32,
    pub disk_mb: u32,
    pub persistent: bool,
}
impl Default for VercelConfig {
    fn default() -> Self {
        Self {
            runtime: None,
            image: DEFAULT_VERCEL_IMAGE.into(),
            task_id: "default".into(),
            cwd: DEFAULT_VERCEL_CWD.into(),
            timeout: 60,
            cpu: 1.0,
            memory_mb: 5120,
            disk_mb: DEFAULT_CONTAINER_DISK_MB,
            persistent: true,
        }
    }
}
pub enum Source<'a> {
    Snapshot(&'a str),
    Runtime(&'a str),
    Image(&'a str),
}
impl VercelConfig {
    pub fn sandbox_timeout(&self) -> u64 {
        self.timeout.max(300)
    }
    pub fn source<'a>(&'a self, store: &'a Value) -> RegistryResult<Source<'a>> {
        self.validate()?;
        if let Some(id) = store
            .get(self.task_id.as_str())
            .and_then(Value::as_str)
            .filter(|id| self.persistent && valid_id(id))
        {
            return Ok(Source::Snapshot(id));
        }
        if let Some(runtime) = self.runtime.as_deref().filter(|s| !s.is_empty()) {
            return Ok(Source::Runtime(runtime));
        }
        Ok(Source::Image(if self.image.is_empty() {
            DEFAULT_VERCEL_IMAGE
        } else {
            self.image.as_str()
        }))
    }
    pub fn resolve_cwd(&mut self, home: &str, workspace: &str) {
        match self.cwd.as_str() {
            "~" if home.starts_with('/') => self.cwd = home.into(),
            "" | DEFAULT_VERCEL_CWD => {
                self.cwd = if workspace.starts_with('/') {
                    workspace
                } else {
                    DEFAULT_VERCEL_CWD
                }
                .into()
            }
            _ => {}
        }
    }
}
impl RemoteConfig for VercelConfig {
    fn backend(&self) -> Backend {
        Backend::Vercel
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
        if !matches!(self.disk_mb, 0 | DEFAULT_CONTAINER_DISK_MB) {
            return Err("unsupported Vercel disk allocation");
        }
        if !valid_id(&self.task_id) {
            return Err("invalid Vercel task");
        }
        if let Some(runtime) = self.runtime.as_deref().filter(|s| !s.is_empty()) {
            if !valid_id(runtime) {
                return Err("invalid Vercel runtime");
            }
        } else if !self.image.is_empty() && !valid_image(&self.image) {
            return Err("invalid Vercel image");
        }
        sandbox_resources(self.cpu, self.memory_mb)?;
        Ok(())
    }
    fn release(&self) -> Release {
        Release::Stop
    }
    fn snapshot(&self) -> bool {
        self.persistent
    }
}
