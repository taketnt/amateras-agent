//! Host-owned terminal extension contracts. Registration never loads code from configuration.
use crate::terminal_backends::{
    environment_session_env::valid_cwd,
    local_secret_handoff::valid_env_name,
    plugin::{Kind, Provider, SandboxIdentity},
    streams::{Scope, TerminalResult},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub const BUILTINS: &[&str] = &["local", "ssh", "docker"];
pub fn valid_backend_name(name: &str) -> bool {
    name.len() <= 96
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-.".contains(&c))
        && !name.contains("..")
        && !name.ends_with('.')
}
pub fn valid_remote_path(path: &str) -> bool {
    valid_cwd(path) && !path.split('/').any(|s| s == "..") && path != "/"
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub display_name: String,
    pub description: String,
    pub is_remote: bool,
    pub is_container: bool,
    pub supports_streams: bool,
    pub serves_hosted_scopes: bool,
    pub session_isolated_when_nonpersistent: bool,
    pub default_cwd: Option<String>,
    pub cache_path_base: Option<String>,
    pub strip_env_keys: BTreeSet<String>,
}
impl Capabilities {
    pub fn new(name: &str, kind: Kind) -> Self {
        Self {
            display_name: name.into(),
            description: format!("Run commands in a {name} environment."),
            is_remote: kind != Kind::Local,
            is_container: kind == Kind::Sandbox,
            supports_streams: false,
            serves_hosted_scopes: false,
            session_isolated_when_nonpersistent: false,
            default_cwd: None,
            cache_path_base: None,
            strip_env_keys: BTreeSet::new(),
        }
    }
    pub fn validate(&self, provider: &dyn Provider) -> TerminalResult<()> {
        let kind = provider.kind();
        let builtin = BUILTINS.contains(&provider.name());
        if !valid_backend_name(provider.name())
            || !clean_label(&self.display_name)
            || !clean_label(&self.description)
        {
            return Err("invalid terminal provider metadata");
        }
        if !matches!(
            (provider.name(), kind),
            ("local", Kind::Local)
                | ("ssh", Kind::Transport | Kind::Shell)
                | ("docker", Kind::Sandbox)
        ) && builtin
        {
            return Err("incompatible built-in terminal kind");
        }
        if !builtin && !matches!(kind, Kind::Shell | Kind::Sandbox) {
            return Err("plugin must supply a shell or sandbox");
        }
        if self.serves_hosted_scopes
            && (builtin || provider.uses_host_filesystem() || !self.is_remote || !self.is_container)
        {
            return Err("invalid hosted terminal capabilities");
        }
        if (self.is_container || self.is_remote) && kind == Kind::Local
            || !self.is_remote && matches!(provider.name(), "ssh" | "docker")
        {
            return Err("incompatible terminal capabilities");
        }
        if self
            .default_cwd
            .as_deref()
            .is_some_and(|v| !valid_remote_path(v))
            || self
                .cache_path_base
                .as_deref()
                .is_some_and(|v| !valid_remote_path(v))
        {
            return Err("invalid provider directory");
        }
        if self.strip_env_keys.iter().any(|name| !valid_env_name(name)) {
            return Err("invalid provider secret name");
        }
        Ok(())
    }
    pub fn env_description(&self) -> String {
        if self.is_remote {
            format!("a {} environment (likely Linux)", self.display_name)
        } else {
            format!("a {} environment", self.display_name)
        }
    }
}
pub fn clean_label(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 512
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ready,
    NeedsSetup,
    Unavailable,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Check {
    pub status: Status,
    pub label: String,
    pub detail: String,
}
impl Check {
    pub fn availability(name: &str, ready: bool) -> Self {
        Self {
            status: if ready {
                Status::Ready
            } else {
                Status::NeedsSetup
            },
            label: format!("{name} backend"),
            detail: if ready {
                "configured"
            } else {
                "not configured"
            }
            .into(),
        }
    }
    pub fn valid(&self) -> bool {
        clean_label(&self.label) && (self.detail.is_empty() || clean_label(&self.detail))
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Resources {
    pub cpu: f64,
    pub memory_mb: u64,
    pub disk_mb: u64,
    pub persistent: bool,
}
impl Resources {
    pub fn validate(&self) -> TerminalResult<()> {
        if !self.cpu.is_finite()
            || self.cpu < 0.0
            || self.memory_mb.checked_mul(1048576).is_none()
            || self.disk_mb.checked_mul(1048576).is_none()
        {
            return Err("invalid terminal resource limits");
        }
        Ok(())
    }
}
/// A typed, non-secret request. Credentials and the host environment are never
/// forwarded as part of the configuration.
#[derive(Clone, PartialEq)]
pub struct Settings {
    pub task_id: String,
    pub cwd: String,
    pub timeout: Duration,
    pub image: Option<String>,
    pub resources: Option<Resources>,
    pub ssh: Option<SshEndpoint>,
}
#[derive(Clone, PartialEq, Eq)]
pub struct SshEndpoint {
    pub host: String,
    pub user: String,
    pub port: u16,
}
impl SshEndpoint {
    pub fn validate(&self) -> TerminalResult<()> {
        if !crate::terminal_backends::ssh::valid_host(&self.host)
            || self.port == 0
            || (!self.user.is_empty()
                && !crate::terminal_backends::remote_common::valid_id(&self.user))
        {
            return Err("invalid SSH endpoint");
        }
        Ok(())
    }
}
impl Settings {
    pub fn validate(&self, name: &str, caps: &Capabilities) -> TerminalResult<()> {
        if !clean_label(&self.task_id)
            || self.task_id.trim() != self.task_id
            || !valid_cwd(&self.cwd)
            || self.timeout.is_zero()
        {
            return Err("invalid terminal session settings");
        }
        if self.ssh.is_some() != (name == "ssh") {
            return Err("endpoint does not match terminal backend");
        }
        if let Some(ssh) = &self.ssh {
            ssh.validate()?
        }
        if caps.is_container != self.resources.is_some() {
            return Err("resources do not match terminal backend");
        }
        if let Some(resources) = &self.resources {
            resources.validate()?
        }
        if name == "docker" && self.image.is_none() {
            return Err("local Docker image required");
        }
        if self.image.as_deref().is_some_and(|s| {
            !caps.is_container || !crate::terminal_backends::remote_common::valid_image(s)
        }) {
            return Err("invalid terminal image");
        }
        Ok(())
    }
}
pub struct Binding<'a> {
    pub scope: &'a Scope,
    pub principal: Option<&'a SandboxIdentity>,
    pub settings: &'a Settings,
}
pub trait SetupUi {
    fn message(&mut self, message: &str);
    fn confirm(&mut self, message: &str) -> bool;
}

pub fn filter_environment(
    input: &BTreeMap<String, String>,
    blocked: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let keys = blocked
        .iter()
        .map(|k| k.to_ascii_uppercase())
        .collect::<BTreeSet<_>>();
    input
        .iter()
        .filter(|(k, _)| !keys.contains(&k.to_ascii_uppercase()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}
pub use crate::terminal_backends::{
    backends::Environment as TerminalEnvironment, plugin::Provider as TerminalEnvironmentProvider,
    streams::ProcessHandle,
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ShellScript {
        script: String,
        login: bool,
        timeout: i64,
        stdin: Option<String>,
    }
}
