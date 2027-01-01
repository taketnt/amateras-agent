//! Local session facade. Local execution still requires an explicitly provisioned host and gate.
use super::{
    environment::{BaseEnvironment, CommandResult},
    environment_foreground::Foreground,
    environment_session_env::SessionEnv,
    streams::{ExecutionHost, Scope, TerminalResult},
};
use crate::approval::context::{ApprovalContext, ScopedGate};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

pub const TERMINAL_TEMP_MAX_IDLE_HOURS: u64 = 24;
pub fn msys_drive_to_windows(cwd: &str) -> String {
    let Some(path) = cwd
        .strip_prefix("/cygdrive/")
        .or_else(|| cwd.strip_prefix("/mnt/"))
        .or_else(|| cwd.strip_prefix('/'))
    else {
        return cwd.into();
    };
    let (drive, tail) = path.split_once('/').unwrap_or((path, ""));
    if drive.len() != 1 || !drive.as_bytes()[0].is_ascii_alphabetic() {
        return cwd.into();
    }
    format!(
        "{}:\\{}",
        drive.to_ascii_uppercase(),
        tail.replace('/', "\\")
    )
}
pub fn windows_to_msys_path(cwd: &str) -> String {
    let b = cwd.as_bytes();
    if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
        return cwd.into();
    }
    format!("/{}/", char::from(b[0]).to_ascii_lowercase())
        + cwd[2..].replace('\\', "/").trim_start_matches('/')
}
pub fn resolve_local_initial_cwd(
    cwd: &str,
    launch: Option<&Path>,
    home: &Path,
    is_dir: impl Fn(&Path) -> bool,
) -> PathBuf {
    let current = launch.unwrap_or(home);
    if cwd.is_empty() {
        return current.into();
    }
    if cwd == "~" {
        return home.into();
    }
    if let Some(tail) = cwd.strip_prefix("~/") {
        return home.join(tail.trim_start_matches('/'));
    }
    let path = Path::new(cwd);
    if path.is_absolute() {
        return path.to_path_buf();
    }
    let candidate = current.join(path);
    if !is_dir(&candidate) && current.ends_with(path) {
        current.to_path_buf()
    } else {
        candidate
    }
}
pub fn resolve_safe_cwd(
    cwd: &Path,
    root: &Path,
    usable: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if !cwd.is_absolute()
        || !root.is_absolute()
        || cwd
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return None;
    }
    cwd.ancestors()
        .take_while(|p| p.starts_with(root))
        .find(|p| usable(p))
        .map(Path::to_path_buf)
}
pub fn build_subprocess_env(settings: &BTreeMap<String, String>) -> TerminalResult<SessionEnv> {
    SessionEnv::new(settings)
}
pub struct LocalEnvironment {
    inner: BaseEnvironment,
    initial_cwd: String,
    persistent: bool,
}
impl LocalEnvironment {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        scope: Scope,
        host: Arc<dyn ExecutionHost>,
        foreground: Arc<Foreground>,
        cwd: &str,
        env: SessionEnv,
        timeout: Duration,
        limit: usize,
        persistent: bool,
    ) -> TerminalResult<Self> {
        Ok(Self {
            inner: BaseEnvironment::new(scope, host, foreground, cwd, env, timeout, limit)?,
            initial_cwd: cwd.to_owned(),
            persistent,
        })
    }
    pub fn cwd(&self) -> &str {
        if self.persistent {
            self.inner.cwd()
        } else {
            &self.initial_cwd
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
        let dir = if self.persistent {
            cwd
        } else {
            Some(cwd.filter(|s| !s.is_empty()).unwrap_or(&self.initial_cwd))
        };
        self.inner
            .execute(ctx, Some(gate), command, dir, timeout, stdin)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("INVOCATION_ID", InputType::Text, None),
        Input::new("SHELL", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    TerminalCfg {
        shell_init_files,
        auto_source_bashrc => true,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct PendingPosixGroupKill {
        proc: serde_json::Value,
        pgid: i64,
        expected_start: serde_json::Value,
        descendants: Vec<serde_json::Value>,
        term_sent_at: f64,
    }
}

pub fn matches_spawn_compatible_shells(value: &str) -> bool {
    matches!(value, "bash" | "zsh" | "sh" | "dash" | "ksh" | "mksh")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        cwd_observed,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    TerminalCfg {
        shell_init_files || [],
    }
}

crate::native::inputs::required! {
    BusEnv {
        dbus_session_bus_address ["DBUS_SESSION_BUS_ADDRESS"],
    }
    Result {
        cwd,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    BusEnv {
        dbus_session_bus_address ["DBUS_SESSION_BUS_ADDRESS"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    RunEnv {
        dbus_session_bus_address ["DBUS_SESSION_BUS_ADDRESS"],
        path ["PATH"] => "",
    }
    TerminalCfg {
        auto_source_bashrc => true,
    }
}

crate::native::inputs::edits! {
    ProbeEnv {
        pop_dbus_session_bus_address remove ["DBUS_SESSION_BUS_ADDRESS"] => null,
    }
    Result {
        pop_cwd remove ["cwd"] => null,
        pop_cwd_observed remove ["cwd_observed"] => null,
    }
    RunEnv {
        pop_wayland_display remove ["WAYLAND_DISPLAY"] => null,
    }
}

crate::native::inputs::assign! {
    Result {
        set_cwd ["cwd"],
    }
}

crate::native::inputs::checks! {
    Result {
        has_cwd_observed ["cwd_observed"] truthy,
    }
}
