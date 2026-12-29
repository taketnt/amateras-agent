//! Resolve terminal backends without auto-discovery, downloads or fallback to the local host.
use super::{
    environment::{BaseEnvironment, CommandResult},
    environment_foreground::Foreground,
    environment_session_env::{valid_cwd, SessionEnv},
    local::LocalEnvironment,
    plugin::{self, Kind, Provider, SandboxIdentity},
    streams::{Scope, TerminalResult},
};
use crate::approval::context::{ApprovalContext, ScopedGate};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

pub fn bound_env_type(overrides: &Value) -> Option<&str> {
    match overrides["env_type"].as_str() {
        Some("device") => Some("device"),
        Some("ssh")
            if overrides["ssh_host"]
                .as_str()
                .is_some_and(|v| !v.trim().is_empty()) =>
        {
            Some("ssh")
        }
        _ => None,
    }
}
pub fn task_env_type<'a>(config: &'a Value, overrides: &'a Value) -> TerminalResult<&'a str> {
    bound_env_type(overrides)
        .or_else(|| config["env_type"].as_str())
        .filter(|n| !n.trim().is_empty())
        .ok_or("missing terminal backend")
}
pub struct Options {
    pub scope: Scope,
    pub principal: Option<SandboxIdentity>,
    pub backend: String,
    pub cwd: String,
    pub timeout: Duration,
    pub output_limit: usize,
    pub settings: SessionEnv,
    pub local_persistent: bool,
}
enum Shell {
    Local(LocalEnvironment),
    Isolated(BaseEnvironment),
}
pub struct Environment {
    pub(crate) provider: Arc<dyn Provider>,
    pub(crate) scope: Scope,
    pub(crate) principal: Option<SandboxIdentity>,
    pub(crate) persistent: bool,
    foreground: Arc<Foreground>,
    shell: Shell,
    closed: bool,
}
impl Environment {
    pub fn scope(&self) -> &Scope {
        &self.scope
    }
    pub fn persistent(&self) -> bool {
        self.persistent
    }
    pub fn backend(&self) -> &str {
        self.provider.name()
    }
    pub fn cwd(&self) -> &str {
        match &self.shell {
            Shell::Local(e) => e.cwd(),
            Shell::Isolated(e) => e.cwd(),
        }
    }
    pub fn execute(
        &mut self,
        ctx: &ApprovalContext,
        gate: &mut ScopedGate,
        command: &str,
        cwd: Option<&str>,
        timeout: Option<Duration>,
        stdin: Option<String>,
    ) -> TerminalResult<CommandResult> {
        if self.closed || !self.scope.matches(ctx) {
            return Err("inactive terminal scope");
        }
        match &mut self.shell {
            Shell::Local(e) => e.execute(ctx, gate, command, cwd, timeout, stdin),
            Shell::Isolated(e) => e.execute(ctx, Some(gate), command, cwd, timeout, stdin),
        }
    }
    pub(crate) fn close(&mut self, idle: bool, force: bool) -> TerminalResult<()> {
        if self.closed {
            return Ok(());
        }
        self.foreground.kill_live_foreground_processes(true);
        if idle && self.persistent {
            self.provider.stop_idle(&self.scope)?;
        } else {
            self.provider.cleanup(&self.scope, force)?;
        }
        self.closed = true;
        Ok(())
    }
}
impl Drop for Environment {
    fn drop(&mut self) {
        let _ = self.close(false, false);
    }
}
#[derive(Default)]
pub struct BackendRegistry {
    providers: BTreeMap<String, Arc<dyn Provider>>,
}
impl BackendRegistry {
    pub fn register(&mut self, p: Arc<dyn Provider>) -> TerminalResult<()> {
        let name = p.name().to_owned();
        if name.trim().is_empty()
            || name.trim() != name
            || self.providers.contains_key(&name)
            || (name == "local") != (p.kind() == Kind::Local)
        {
            return Err("invalid or duplicate terminal backend");
        }
        self.providers.insert(name, p);
        Ok(())
    }
    pub fn check(&self, name: &str, hosted: bool) -> TerminalResult<()> {
        let p = self.providers.get(name).ok_or("unknown terminal backend")?;
        if hosted && (p.uses_host_filesystem() || !matches!(p.kind(), Kind::Sandbox | Kind::Shell))
        {
            return Err("backend not isolated");
        }
        if !p.available() {
            return Err("configured backend unavailable");
        }
        Ok(())
    }
    pub fn create_environment(&self, options: Options) -> TerminalResult<Environment> {
        let Options {
            scope,
            principal,
            backend,
            cwd,
            timeout,
            output_limit,
            settings,
            local_persistent,
        } = options;
        self.check(&backend, principal.is_some())?;
        if !valid_cwd(&cwd)
            || timeout.is_zero()
            || output_limit == 0
            || scope.session_id.trim().is_empty()
            || scope.session_key.trim().is_empty()
        {
            return Err("invalid terminal configuration");
        }
        let provider = self
            .providers
            .get(&backend)
            .ok_or("unregistered provider")?
            .clone();
        let opened = provider.bind(&scope, principal.as_ref())?;
        plugin::validate_opening(provider.as_ref(), &opened, &scope, principal.as_ref())?;
        let foreground = Arc::new(Foreground::default());
        let persistent = if opened.kind == Kind::Local {
            local_persistent
        } else {
            opened.persistent
        };
        let shell = if opened.kind == Kind::Local {
            Shell::Local(LocalEnvironment::new(
                scope.clone(),
                opened.host,
                foreground.clone(),
                &cwd,
                settings,
                timeout,
                output_limit,
                persistent,
            )?)
        } else {
            Shell::Isolated(BaseEnvironment::new(
                scope.clone(),
                opened.host,
                foreground.clone(),
                &cwd,
                settings,
                timeout,
                output_limit,
            )?)
        };
        Ok(Environment {
            provider,
            scope,
            principal,
            persistent,
            foreground,
            shell,
            closed: false,
        })
    }
}
