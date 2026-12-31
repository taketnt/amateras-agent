//! Session shell gate. Successful validation only returns a local request.
use super::{
    session_busy_controls::authorize,
    session_controls::{denied, fields, text, AuthorityConnection, ControlResult},
    session_local::LocalSessionAdapter,
};
use crate::{
    approval::{detection::patterns::classify, tool_policy::Decision},
    persistence::core::errors::AuthorityRefusal,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub const TIMEOUT_SECONDS: u64 = 30;
pub struct LocalTerminal<'a> {
    pub sid: &'a str,
    pub key: &'a str,
    pub adapter: &'a LocalSessionAdapter,
    pub source: &'a Arc<Value>,
    pub live: &'a [Arc<Value>],
    pub backend: &'a str,
    pub cwd: &'a Path,
}
pub struct ShellRequest {
    pub command: String,
    pub cwd: PathBuf,
    pub timeout_seconds: u64,
}
pub fn shell_exec(
    c: &AuthorityConnection,
    params: &Value,
    terminal: &LocalTerminal<'_>,
    approved: impl FnOnce(&str, &Path) -> bool,
) -> ControlResult<ShellRequest> {
    fields(params, &["session_id", "profile", "command"])?;
    let command = text(&params["command"])?;
    let sid = authorize(c, params, true)?;
    if sid != terminal.sid
        || terminal.source["platform"] != "local"
        || !terminal
            .adapter
            .authorize_source(terminal.key, terminal.source, terminal.live)
    {
        return Err(denied());
    }
    if !matches!(
        terminal.backend.trim().to_ascii_lowercase().as_str(),
        "" | "local"
    ) {
        return Err(AuthorityRefusal::new("unsupported_terminal_backend"));
    }
    if !matches!(classify(command), Decision::Allow) {
        return Err(AuthorityRefusal::new("dangerous_command"));
    }
    if !terminal.cwd.is_absolute() || !terminal.cwd.is_dir() {
        return Err(AuthorityRefusal::new("cwd_unavailable"));
    }
    let cwd = terminal
        .cwd
        .canonicalize()
        .map_err(|_| AuthorityRefusal::new("cwd_unavailable"))?;
    if !approved(command, &cwd) {
        return Err(denied());
    }
    Ok(ShellRequest {
        command: command.into(),
        cwd,
        timeout_seconds: TIMEOUT_SECONDS,
    })
}
pub fn captured(stdout: &str, stderr: &str, code: i32, redact: impl Fn(&str) -> String) -> Value {
    let tail = |s: &str, n: usize| {
        let clean = redact(s);
        clean
            .chars()
            .skip(clean.chars().count().saturating_sub(n))
            .collect::<String>()
    };
    json!({"stdout":tail(stdout,4000),"stderr":tail(stderr,2000),"code":code})
}

crate::native::inputs::fields! {
    Params {
        command,
    }
}
