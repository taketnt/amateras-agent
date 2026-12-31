//! Remote leases are issued by an authorized host. No ambient environment or credentials.
use super::process_registry::{ProcessHost, ProcessRegistry, RegistryResult, Start};
use crate::tools::process_registry_access::Caller;

pub const REMOTE_KILL_TIMEOUT_S: u64 = 5;
pub fn bash_argv(command: &str, login: bool) -> Vec<&str> {
    if login {
        vec!["bash", "-l", "-c", command]
    } else {
        vec!["bash", "-c", command]
    }
}
pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with('-')
        && !matches!(s, "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub fn valid_image(s: &str) -> bool {
    if s.is_empty()
        || s.len() > 512
        || s.starts_with(['-', '/'])
        || s.contains("://")
        || s.to_ascii_lowercase().contains("nousresearch/")
    {
        return false;
    }
    let base = if let Some((base, digest)) = s.split_once('@') {
        let Some(hex) = digest.strip_prefix("sha256:") else {
            return false;
        };
        if hex.len() != 64 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return false;
        }
        base
    } else {
        s
    };
    base.split('/').all(|part| {
        !part.is_empty()
            && !matches!(part, "." | "..")
            && !part.starts_with(':')
            && !part.ends_with(':')
            && !part.contains("::")
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b))
    })
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Ssh,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    Disconnect,
    Stop,
    Delete,
    Terminate,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Attach,
    Execute,
    Snapshot,
    Release(Release),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    pub owner: Caller,
    pub backend: Backend,
    pub remote_id: String,
    pub generation: u64,
    pub expires_at: Option<u64>,
}
pub trait RemoteConfig {
    fn backend(&self) -> Backend;
    fn task(&self) -> &str;
    fn cwd(&self) -> &str;
    fn timeout(&self) -> u64;
    fn validate(&self) -> RegistryResult<()>;
    fn release(&self) -> Release;
    fn snapshot(&self) -> bool {
        false
    }
    fn probe_only(&self) -> bool {
        false
    }
}
/// Host verifies the provider, profile, running state and lease generation against
/// its own inventory. Spawn must consume the approved lease binding atomically
/// and enforce the supplied timeout. Cleanup must reject active or replaced leases.
pub trait RemoteHost<C: RemoteConfig>: ProcessHost {
    fn authorize_remote(&mut self, lease: &Lease, config: &C, action: Action)
        -> RegistryResult<()>;
    /// Persist snapshot metadata atomically in the caller's profile before returning.
    fn snapshot_remote(&mut self, lease: &Lease) -> RegistryResult<String>;
    fn release_remote(&mut self, lease: &Lease, mode: Release) -> RegistryResult<()>;
}
pub struct RemoteEnvironment<C> {
    config: C,
    lease: Lease,
    snapshot: Option<String>,
    closing: bool,
    closed: bool,
}
impl<C: RemoteConfig> RemoteEnvironment<C> {
    pub fn attach<H: RemoteHost<C>>(
        registry: &mut ProcessRegistry<H>,
        caller: &Caller,
        config: C,
        lease: Lease,
    ) -> RegistryResult<Self> {
        config.validate()?;
        if !valid_id(config.task())
            || config.task() != caller.task_id
            || config.timeout() == 0
            || config.cwd().trim().is_empty()
            || config.cwd().chars().any(char::is_control)
            || lease.backend != config.backend()
            || lease.generation == 0
            || !valid_id(&lease.remote_id)
            || caller.sandbox_key.trim().is_empty()
        {
            return Err("invalid remote configuration or lease");
        }
        let env = Self {
            config,
            lease,
            snapshot: None,
            closing: false,
            closed: false,
        };
        env.check(&mut registry.host, caller, Action::Attach)?;
        Ok(env)
    }
    fn check(
        &self,
        host: &mut impl RemoteHost<C>,
        caller: &Caller,
        action: Action,
    ) -> RegistryResult<()> {
        if self.closed
            || &self.lease.owner != caller
            || self.lease.expires_at.is_some_and(|t| t <= host.now())
        {
            return Err("remote lease unavailable");
        }
        host.authorize_remote(&self.lease, &self.config, action)
    }
    pub fn config(&self) -> &C {
        &self.config
    }
    pub fn is_closed(&self) -> bool {
        self.closed
    }
    pub fn spawn<H: RemoteHost<C>>(
        &self,
        registry: &mut ProcessRegistry<H>,
        caller: &Caller,
        command: &str,
        notify_on_complete: bool,
    ) -> RegistryResult<String> {
        if self.closing
            || self.config.probe_only()
            || command.trim().is_empty()
            || command.contains('\0')
        {
            return Err("remote execution unavailable");
        }
        self.check(&mut registry.host, caller, Action::Execute)?;
        registry.spawn(
            caller,
            Start {
                command,
                cwd: Some(self.config.cwd()),
                pty: false,
                notify_on_complete,
            },
        )
    }
    /// Retain a completed snapshot on release failure. Retrying cleanup never
    /// issues another snapshot or allows new writes after the snapshot.
    pub fn cleanup<H: RemoteHost<C>>(
        &mut self,
        registry: &mut ProcessRegistry<H>,
        caller: &Caller,
    ) -> RegistryResult<Option<String>> {
        if caller != &self.lease.owner {
            return Err("different remote owner");
        }
        if self.closed {
            return Ok(self.snapshot.clone());
        }
        if registry
            .rows
            .values()
            .any(|r| r.running() && r.owner.sandbox_key == caller.sandbox_key)
        {
            return Err("remote processes still active");
        }
        let mode = self.config.release();
        if self.config.snapshot() && self.snapshot.is_none() {
            self.check(&mut registry.host, caller, Action::Snapshot)?;
            self.closing = true;
            let id = registry.host.snapshot_remote(&self.lease)?;
            if !valid_id(&id) {
                return Err("invalid snapshot identifier");
            }
            self.snapshot = Some(id);
        }
        self.check(&mut registry.host, caller, Action::Release(mode))?;
        self.closing = true;
        registry.host.release_remote(&self.lease, mode)?;
        self.closed = true;
        Ok(self.snapshot.clone())
    }
}
