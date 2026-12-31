//! SSH configuration and multiplexing metadata. Trust store and transport belong to the host.
use super::{process_registry::RegistryResult, remote_common::*};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    net::IpAddr,
    path::{Path, PathBuf},
};

pub const CONTROL_DIR_MAX_BYTES: usize = 103 - "/0123456789abcdef.sock".len() - 17;
pub const CONNECT_TIMEOUT: u64 = 10;
pub const KEEPALIVE_INTERVAL: u64 = 15;
pub const KEEPALIVE_COUNT: u8 = 3;
pub const CONTROL_PERSIST: u64 = 300;
pub type SshEnvironment = RemoteEnvironment<SshConfig>;
pub struct SshConfig {
    pub task_id: String,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub cwd: String,
    pub timeout: u64,
    pub probe_only: bool,
    pub persistent: bool,
}
impl SshConfig {
    pub fn new(task_id: &str, host: &str, user: &str) -> Self {
        Self {
            task_id: task_id.into(),
            host: host.into(),
            user: user.into(),
            port: 22,
            cwd: "~".into(),
            timeout: 60,
            probe_only: false,
            persistent: true,
        }
    }
    pub fn target(&self) -> String {
        if self.user.is_empty() {
            self.host.clone()
        } else {
            format!("{}@{}", self.user, self.host)
        }
    }
    /// profile identifies the trusted SSH configuration, without key material.
    pub fn control_socket(
        &self,
        dir: &Path,
        uid: u32,
        profile: &str,
        session: &str,
    ) -> RegistryResult<PathBuf> {
        self.validate()?;
        if !valid_id(profile) || !valid_id(session) || !is_private_runtime_dir(dir, uid) {
            return Err("unsafe SSH control directory or identity");
        }
        let mut key = format!(
            "{}:{}:{}:{}",
            self.target(),
            self.port,
            profile,
            self.task_id
        );
        if self.probe_only {
            key.push_str(&format!(":probe:{session}"))
        }
        let hash = format!("{:x}", Sha256::digest(key.as_bytes()));
        Ok(dir.join(format!("{}.sock", &hash[..16])))
    }
}
pub fn valid_host(host: &str) -> bool {
    if let Some(v6) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return v6.parse::<std::net::Ipv6Addr>().is_ok();
    }
    host.parse::<IpAddr>().is_ok()
        || (host.len() <= 253
            && host
                .strip_suffix('.')
                .unwrap_or(host)
                .split('.')
                .all(|part| {
                    !part.is_empty()
                        && part.len() <= 63
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
}
impl RemoteConfig for SshConfig {
    fn backend(&self) -> Backend {
        Backend::Ssh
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
        if self.port == 0
            || !valid_host(&self.host)
            || (!self.user.is_empty() && !valid_id(&self.user))
        {
            return Err("invalid SSH endpoint");
        }
        Ok(())
    }
    fn release(&self) -> Release {
        Release::Disconnect
    }
    fn probe_only(&self) -> bool {
        self.probe_only
    }
}
pub fn coerce_ssh_remote_cwd(
    cwd: &str,
    launch_dirs: &[&str],
    subprocess_home: &str,
    real_home: &str,
) -> String {
    let cwd = cwd.trim();
    if cwd.is_empty() || launch_dirs.contains(&cwd) {
        return "~".into();
    }
    if cwd.starts_with('/')
        && subprocess_home.starts_with('/')
        && subprocess_home != real_home
        && subprocess_home != "/"
    {
        if let Ok(relative) = Path::new(cwd).strip_prefix(subprocess_home) {
            return Path::new("~")
                .join(relative)
                .to_string_lossy()
                .trim_end_matches('/')
                .to_owned();
        }
    }
    cwd.into()
}
#[cfg(unix)]
pub fn is_private_runtime_dir(path: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    path.is_absolute()
        && path.as_os_str().len() <= CONTROL_DIR_MAX_BYTES
        && path.canonicalize().is_ok_and(|p| p == path)
        && path
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
}
#[cfg(not(unix))]
pub fn is_private_runtime_dir(_: &Path, _: u32) -> bool {
    false
}
#[derive(Default)]
pub struct ControlSockets(BTreeMap<PathBuf, usize>);
impl ControlSockets {
    pub fn acquire(&mut self, path: PathBuf) {
        *self.0.entry(path).or_default() += 1
    }
    pub fn release(&mut self, path: &Path) -> bool {
        let Some(count) = self.0.get_mut(path) else {
            return false;
        };
        *count -= 1;
        if *count == 0 {
            self.0.remove(path);
            true
        } else {
            false
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("XDG_RUNTIME_DIR", InputType::Text, None)]
};
