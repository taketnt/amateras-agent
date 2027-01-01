//! Typed provider boundary. Hosts register already-provisioned implementations explicitly.
use super::streams::{ExecutionHost, Scope, TerminalResult};
use crate::agent::terminal_env_provider::{Binding, Capabilities, Check, Settings, SetupUi};
use std::{path::Path, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Local,
    Sandbox,
    Shell,
    Transport,
}
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SandboxIdentity {
    tenant: String,
    user: String,
    agent: String,
}
impl SandboxIdentity {
    pub fn tenant(&self) -> &str {
        &self.tenant
    }
    pub fn user(&self) -> &str {
        &self.user
    }
    pub fn agent(&self) -> &str {
        &self.agent
    }
    pub fn new(tenant: &str, user: &str, agent: &str) -> TerminalResult<Self> {
        if [tenant, user, agent]
            .iter()
            .any(|s| s.trim().is_empty() || s.trim() != *s || s.chars().any(char::is_control))
        {
            return Err("invalid sandbox principal");
        }
        Ok(Self {
            tenant: tenant.into(),
            user: user.into(),
            agent: agent.into(),
        })
    }
}
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    fn kind(&self) -> Kind;
    fn uses_host_filesystem(&self) -> bool;
    /// Cheap local availability only. Discovery must not start a service.
    fn available(&self) -> bool;
    fn capabilities(&self) -> Capabilities {
        Capabilities::new(self.name(), self.kind())
    }
    fn check_requirements(&self, _settings: &Settings) -> TerminalResult<()> {
        self.available()
            .then_some(())
            .ok_or("terminal backend unavailable")
    }
    fn probe(&self) -> Check {
        Check::availability(self.name(), self.available())
    }
    fn doctor_checks(&self) -> Vec<Check> {
        vec![self.probe()]
    }
    fn setup_instructions(&self) -> Vec<String> {
        Vec::new()
    }
    fn post_setup(&self, _ui: &mut dyn SetupUi) -> TerminalResult<()> {
        Ok(())
    }
    fn bind_configured(&self, request: Binding<'_>) -> TerminalResult<Opening> {
        self.bind(request.scope, request.principal)
    }
    /// Return an already-bound host. This operation must not spawn a process.
    fn bind(&self, scope: &Scope, principal: Option<&SandboxIdentity>) -> TerminalResult<Opening>;
    fn has_running_process(&self, _scope: &Scope) -> bool {
        false
    }
    fn stop_idle(&self, _scope: &Scope) -> TerminalResult<()> {
        Err("suspension unsupported")
    }
    fn cleanup(&self, scope: &Scope, force_remove: bool) -> TerminalResult<()>;
}
pub struct Opening {
    pub scope: Scope,
    pub identity: Option<SandboxIdentity>,
    pub kind: Kind,
    pub host: Arc<dyn ExecutionHost>,
    pub scratch: String,
    pub persistent: bool,
}
pub fn leave_plugin_host(opened: &Opening) -> TerminalResult<()> {
    match opened.kind {
        Kind::Sandbox | Kind::Shell => Ok(()),
        _ => Err("plugin host may only return a sandbox or shell opening"),
    }
}
pub fn hosted_shell(opened: &Opening, identity: &SandboxIdentity) -> TerminalResult<()> {
    leave_plugin_host(opened)?;
    if opened.identity.as_ref() != Some(identity) {
        return Err("foreign sandbox opening");
    }
    Ok(())
}
pub fn validate_opening(
    provider: &dyn Provider,
    opened: &Opening,
    scope: &Scope,
    identity: Option<&SandboxIdentity>,
) -> TerminalResult<()> {
    if provider.kind() != opened.kind
        || &opened.scope != scope
        || opened.identity.as_ref() != identity
        || !opened.host.current(scope)
    {
        return Err("terminal opening does not match current authority");
    }
    if let Some(identity) = identity {
        if provider.uses_host_filesystem() {
            return Err("host filesystem unavailable in hosted scope");
        }
        hosted_shell(opened, identity)?;
    }
    if !opened.scratch.starts_with('/')
        || opened.scratch.chars().any(char::is_control)
        || Path::new(&opened.scratch)
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err("invalid terminal scratch path");
    }
    Ok(())
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Teardown {
        prefix: Vec<String>,
        client_env: std::collections::BTreeMap<String, String>,
    }
}

pub const LAUNCH_WAIT_S: f64 = 5.0;
