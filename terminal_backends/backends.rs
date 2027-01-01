//! Resolve terminal backends without auto-discovery, downloads or fallback to the local host.
use super::terminal_scope::TerminalScope;
use super::{
    environment::{BaseEnvironment, CommandResult},
    environment_foreground::Foreground,
    environment_session_env::{valid_cwd, SessionEnv},
    local::LocalEnvironment,
    plugin::{self, Kind, Provider, SandboxIdentity},
    streams::{Scope, TerminalResult},
};
use crate::agent::terminal_env_provider::{
    clean_label, Binding, Capabilities, Check, Settings, SetupUi, BUILTINS,
};
use crate::approval::context::{ApprovalContext, ScopedGate};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

pub fn bound_env_type(overrides: &Value) -> Option<&str> {
    match overrides["env_type"].as_str() {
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
    if overrides.get("env_type").is_some() && bound_env_type(overrides).is_none() {
        return Err("unsupported terminal binding");
    }
    bound_env_type(overrides)
        .or_else(|| {
            config
                .get("backend")
                .unwrap_or(&config["env_type"])
                .as_str()
        })
        .filter(|n| !n.trim().is_empty())
        .ok_or("missing terminal backend")
}
#[derive(Clone, PartialEq, Eq)]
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
    host: Arc<dyn super::streams::ExecutionHost>,
    services: BTreeMap<String, super::streams::Service>,
    capabilities: Capabilities,
    closed: bool,
    name: String,
    scratch: String,
    pub(crate) initial: Options,
    pub(crate) configured: Option<Settings>,
}
impl Environment {
    pub fn scope(&self) -> &Scope {
        &self.scope
    }
    pub fn persistent(&self) -> bool {
        self.persistent
    }
    pub fn backend(&self) -> &str {
        &self.name
    }
    pub fn get_temp_dir(&self) -> &str {
        &self.scratch
    }
    pub fn settings(&self) -> Option<&Settings> {
        self.configured.as_ref()
    }
    pub fn cwd(&self) -> &str {
        match &self.shell {
            Shell::Local(e) => e.cwd(),
            Shell::Isolated(e) => e.cwd(),
        }
    }
    fn admit(&self, ctx: &ApprovalContext) -> TerminalResult<()> {
        if self.closed
            || !self.scope.matches(ctx)
            || !self.host.current(&self.scope)
            || self.provider.name() != self.name
            || self
                .principal
                .as_ref()
                .is_some_and(|p| p.user() != ctx.requester_id)
        {
            return Err("inactive or foreign terminal scope");
        }
        Ok(())
    }
    pub fn run_in(
        &mut self,
        ctx: &ApprovalContext,
        gate: &mut ScopedGate,
        argv: &[String],
        cwd: Option<&str>,
        stdin: Option<String>,
    ) -> TerminalResult<CommandResult> {
        let command = super::streams::command_from_argv(argv)?;
        self.execute(ctx, gate, &command, cwd, None, stdin)
    }
    pub fn start_service(
        &mut self,
        ctx: &ApprovalContext,
        gate: &mut ScopedGate,
        name: &str,
        argv: &[String],
        cwd: Option<&str>,
    ) -> TerminalResult<()> {
        self.start_command(
            ctx,
            gate,
            name,
            super::streams::command_from_argv(argv)?,
            cwd,
            self.initial.timeout,
        )
    }
    pub fn supports_streams(&self) -> bool {
        self.capabilities.supports_streams
    }
    pub fn timeout(&self) -> Duration {
        self.initial.timeout
    }
    pub(crate) fn start_command(
        &mut self,
        ctx: &ApprovalContext,
        gate: &mut ScopedGate,
        name: &str,
        command: String,
        cwd: Option<&str>,
        timeout: Duration,
    ) -> TerminalResult<()> {
        self.admit(ctx)?;
        if timeout > self.initial.timeout {
            return Err("terminal timeout exceeds configured limit");
        }
        if !self.capabilities.supports_streams {
            return Err("terminal streams unsupported");
        }
        if !super::remote_common::valid_id(name)
            || self.services.contains_key(name)
            || self.services.len() >= 64
        {
            return Err("invalid, duplicate or excessive service name");
        }
        let request = super::streams::Request {
            command,
            cwd: cwd.unwrap_or_else(|| self.cwd()).into(),
            timeout,
            environment: self.initial.settings.clone(),
            stdin: None,
        };
        let child = super::streams::open_stream(
            self.host.as_ref(),
            &self.scope,
            ctx,
            Some(gate),
            &request,
            Some(name),
        )?;
        self.services.insert(
            name.to_owned(),
            super::streams::Service::new(child, request.timeout, self.initial.output_limit),
        );
        Ok(())
    }
    pub fn poll_service(
        &mut self,
        ctx: &ApprovalContext,
        name: &str,
        wait: Duration,
    ) -> TerminalResult<super::streams::ServiceStatus> {
        self.admit(ctx)?;
        self.services
            .get_mut(name)
            .ok_or("unknown terminal service")?
            .poll(self.host.as_ref(), &self.scope, wait)
    }
    pub fn stop_service(
        &mut self,
        ctx: &ApprovalContext,
        name: &str,
        force: bool,
    ) -> TerminalResult<bool> {
        self.admit(ctx)?;
        let Some(service) = self.services.get_mut(name) else {
            return Ok(false);
        };
        service.stop(force);
        if !service.running() {
            self.services.remove(name);
        }
        Ok(true)
    }
    pub fn expire_services(&mut self) {
        for service in self.services.values_mut() {
            service.expire()
        }
    }
    pub fn active_services(&self) -> usize {
        self.services.values().filter(|s| s.running()).count()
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
        self.admit(ctx)?;
        if timeout.is_some_and(|limit| limit > self.initial.timeout) {
            return Err("terminal timeout exceeds configured limit");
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
        if idle && self.active_services() != 0 {
            return Err("terminal services still active");
        }
        self.services.clear();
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
    metadata: BTreeMap<String, Capabilities>,
}
impl BackendRegistry {
    pub fn register(&mut self, p: Arc<dyn Provider>) -> TerminalResult<()> {
        let name = p.name().to_owned();
        if self.providers.contains_key(&name) {
            return Err("duplicate terminal backend");
        }
        let caps = p.capabilities();
        caps.validate(p.as_ref())?;
        self.metadata.insert(name.clone(), caps);
        self.providers.insert(name, p);
        Ok(())
    }
    pub fn register_terminal_environment_provider(
        &mut self,
        p: Arc<dyn Provider>,
    ) -> TerminalResult<()> {
        if BUILTINS.contains(&p.name()) {
            return Err("built-in name reserved");
        }
        self.register(p)
    }
    pub fn plugin_names(&self) -> Vec<String> {
        self.providers
            .keys()
            .filter(|k| !BUILTINS.contains(&k.as_str()))
            .cloned()
            .collect()
    }
    pub fn capabilities(&self, name: &str) -> TerminalResult<&Capabilities> {
        self.metadata.get(name).ok_or("unknown terminal backend")
    }
    pub fn providers(&self) -> impl Iterator<Item = (&str, &Capabilities)> {
        self.metadata.iter().map(|(name, c)| (name.as_str(), c))
    }
    fn provider(&self, name: &str) -> TerminalResult<&Arc<dyn Provider>> {
        let p = self.providers.get(name).ok_or("unknown terminal backend")?;
        if p.name() != name || &p.capabilities() != self.capabilities(name)? {
            return Err("terminal registration changed");
        }
        self.capabilities(name)?.validate(p.as_ref())?;
        Ok(p)
    }
    pub fn probe(&self, name: &str) -> TerminalResult<Check> {
        let check = self.provider(name)?.probe();
        check
            .valid()
            .then_some(check)
            .ok_or("invalid terminal probe")
    }
    pub fn doctor_checks(&self, name: &str) -> TerminalResult<Vec<Check>> {
        let checks = self.provider(name)?.doctor_checks();
        if checks.len() > 128 || !checks.iter().all(Check::valid) {
            return Err("invalid terminal diagnostics");
        }
        Ok(checks)
    }
    pub fn setup_instructions(&self, name: &str) -> TerminalResult<Vec<String>> {
        let lines = self.provider(name)?.setup_instructions();
        if lines.len() > 128 || !lines.iter().all(|s| clean_label(s)) {
            return Err("invalid terminal instructions");
        }
        Ok(lines)
    }
    pub fn post_setup(&self, name: &str, ui: &mut dyn SetupUi) -> TerminalResult<()> {
        self.provider(name)?.post_setup(ui)
    }
    pub fn stripped_env_keys(&self) -> std::collections::BTreeSet<String> {
        self.metadata
            .values()
            .flat_map(|c| c.strip_env_keys.iter().map(|k| k.to_ascii_uppercase()))
            .collect()
    }
    pub fn check(&self, name: &str, hosted: bool) -> TerminalResult<()> {
        let p = self.provider(name)?;
        if hosted && !self.capabilities(name)?.serves_hosted_scopes {
            return Err("provider does not serve hosted scopes");
        }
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
        self.open(options, None)
    }
    /// Resolve paths for this task using the same endpoint and directory as the launch.
    pub fn workspace_paths<'a>(
        &self,
        plan: &'a Prepared,
    ) -> TerminalResult<super::workspace_paths::WorkspacePaths<'a>> {
        if !Arc::ptr_eq(self.provider(plan.backend())?, &plan.provider) {
            return Err("foreign terminal profile");
        }
        let caps = self.capabilities(plan.backend())?;
        let remote_home = plan.remote_home.as_deref();
        let mut paths = super::workspace_paths::WorkspacePaths::new(&plan.profile);
        paths.task_cwd = Some(&plan.settings.cwd);
        paths.plugin_container = caps.is_container;
        paths.remote_home = remote_home;
        Ok(paths)
    }
    pub fn prepare(
        &self,
        profile: &TerminalScope,
        task: &str,
        request: SessionRequest,
    ) -> TerminalResult<Prepared> {
        let name = profile.terminal_env("TERMINAL_ENV", "");
        super::config::verify_identity(profile, request.principal.as_ref())?;
        self.check(name, request.principal.is_some())?;
        let caps = self.capabilities(name)?;
        if request
            .remote_home
            .as_deref()
            .is_some_and(|home| !crate::agent::terminal_env_provider::valid_remote_path(home))
        {
            return Err("invalid remote home");
        }
        let settings =
            super::config::resolve_settings(profile, task, caps, request.remote_home.as_deref())?;
        let options = Options {
            scope: request.scope,
            principal: request.principal,
            backend: name.to_string(),
            cwd: settings.cwd.clone(),
            timeout: settings.timeout,
            output_limit: request.output_limit,
            settings: SessionEnv::new(&crate::agent::terminal_env_provider::filter_environment(
                request.environment.values(),
                &self.stripped_env_keys(),
            ))?,
            local_persistent: super::config::parse_switch(
                profile.terminal_env("TERMINAL_PERSISTENT_SHELL", "true"),
            )?,
        };
        validate_options(&options)?;
        self.provider(name)?.check_requirements(&settings)?;
        Ok(Prepared {
            options,
            settings,
            provider: self.provider(name)?.clone(),
            profile: profile.clone(),
            remote_home: request.remote_home,
        })
    }
    pub fn create_prepared(&self, plan: Prepared) -> TerminalResult<Environment> {
        if !Arc::ptr_eq(&plan.provider, self.provider(&plan.options.backend)?) {
            return Err("terminal provider changed");
        }
        self.open(plan.options, Some(plan.settings))
    }
    pub(crate) fn owns(&self, env: &Environment) -> bool {
        self.provider(env.backend())
            .is_ok_and(|p| Arc::ptr_eq(p, &env.provider))
    }
    fn open(&self, options: Options, configured: Option<Settings>) -> TerminalResult<Environment> {
        validate_options(&options)?;
        let initial = options.clone();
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
        let provider = self.provider(&backend)?.clone();
        let opened = if let Some(settings) = &configured {
            provider.bind_configured(Binding {
                scope: &scope,
                principal: principal.as_ref(),
                settings,
            })?
        } else {
            provider.bind(&scope, principal.as_ref())?
        };
        plugin::validate_opening(provider.as_ref(), &opened, &scope, principal.as_ref())?;
        let host = opened.host.clone();
        let capabilities = self.capabilities(&backend)?.clone();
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
            host,
            capabilities,
            services: BTreeMap::new(),
            closed: false,
            name: backend,
            scratch: opened.scratch,
            initial,
            configured,
        })
    }
}

fn validate_options(options: &Options) -> TerminalResult<()> {
    if !valid_cwd(&options.cwd)
        || options.timeout.is_zero()
        || options.output_limit == 0
        || !clean_label(&options.scope.session_key)
        || !clean_label(&options.scope.session_id)
    {
        return Err("invalid terminal configuration");
    }
    Ok(())
}
pub struct SessionRequest {
    pub scope: Scope,
    pub principal: Option<SandboxIdentity>,
    pub output_limit: usize,
    pub environment: SessionEnv,
    pub remote_home: Option<String>,
}
pub struct Prepared {
    pub(crate) options: Options,
    pub(crate) settings: Settings,
    profile: TerminalScope,
    remote_home: Option<String>,
    provider: Arc<dyn Provider>,
}
impl Prepared {
    pub fn backend(&self) -> &str {
        &self.options.backend
    }
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    pub fn profile_home(&self) -> &std::path::Path {
        self.profile.home()
    }
}

crate::hermes_cli::config::readers! {
    Config {
        local_persistent => true,
        vercel_runtime,
        container_disk => 51200,
        modal_mode,
        ssh_host,
        ssh_user,
    }
    SshConfig {
        host,
        allow_empty_user,
        port => 22,
        key => "",
        sync_files => true,
        persistent => true,
        passthrough_env => true,
    }
}

pub fn matches_bound_env_types(value: &str) -> bool {
    matches!(value, "device")
}

pub fn lookup_probe_failed_reasons(key: &str) -> Option<&'static str> {
    match key {
        "docker" => Some("Docker is installed but the Docker daemon is not running"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        vercel_runtime || "",
    }
    Overrides {
        env_type,
        ssh_host,
    }
}

crate::native::inputs::required! {
    Config {
        env_type,
    }
    Kw {
        cpu,
    }
    ModalState {
        managed_mode_blocked,
        mode,
        selected_backend,
    }
    Res {
        disk,
        persistent_filesystem,
    }
    Spec {
        binary,
        module,
        post,
        pre,
    }
    SshConfig {
        host,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Spec {
        binary ["binary"],
        module ["module"],
        post ["post"],
        pre ["pre"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cc {
        modal_mode,
        vercel_runtime || null,
    }
    Config {
        container_disk => 51200,
        local_persistent => true,
        modal_mode,
        ssh_host,
        ssh_user,
    }
    SshConfig {
        allow_empty_user,
        host,
        key => "",
        passthrough_env => true,
        persistent => true,
        port => 22,
        sync_files => true,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_persist_across_processes ["persist_across_processes"] => false,
    }
    SandboxKwargs {
        set_ephemeral_disk ["ephemeral_disk"],
    }
}

crate::native::inputs::checks! {
    Config {
        has_ssh_host ["ssh_host"] truthy,
        has_ssh_user ["ssh_user"] truthy,
    }
    SshConfig {
        has_allow_empty_user ["allow_empty_user"] truthy,
        has_user ["user"] truthy,
    }
}

crate::native::inputs::normalized! {
    Config {
        vercel_runtime_strip ["vercel_runtime"] trim false true => "",
    }
}
