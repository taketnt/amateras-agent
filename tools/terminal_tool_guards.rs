//! Validate model arguments before constructing a session-specific launch.
//! Authorization is performed separately, immediately before every spawn.
use crate::terminal_backends::streams::TerminalResult;
use serde_json::Value;
use std::time::Duration;
pub const FOREGROUND_MAX_TIMEOUT: u64 = 600;
pub const MAX_COMMAND_BYTES: usize = 128 * 1024;

pub fn validate_workdir(path: &str) -> TerminalResult<()> {
    if !path.starts_with('/')
        || path.len() > 4096
        || !path
            .chars()
            .all(|c| c.is_alphanumeric() || "/\\:_-.~ +@=,".contains(c))
    {
        return Err("workdir must be an absolute path without shell metacharacters");
    }
    Ok(())
}
pub struct Plan<'a> {
    pub command: &'a str,
    pub cwd: Option<&'a str>,
    pub background: bool,
    pub timeout: Duration,
}
impl<'a> Plan<'a> {
    pub fn parse(args: &'a Value, limit: Duration, streams: bool) -> TerminalResult<Self> {
        let map = args.as_object().ok_or("expected terminal arguments")?;
        if map
            .keys()
            .any(|k| !matches!(k.as_str(), "command" | "workdir" | "timeout" | "background"))
        {
            return Err("unsupported terminal argument");
        }
        let command = args["command"].as_str().ok_or("command must be a string")?;
        if command.trim().is_empty() || command.len() > MAX_COMMAND_BYTES || command.contains('\0')
        {
            return Err("invalid terminal command");
        }
        let cwd = args
            .get("workdir")
            .map(|v| v.as_str().ok_or("invalid workdir"))
            .transpose()?;
        if let Some(path) = cwd {
            validate_workdir(path)?
        }
        let timeout = args
            .get("timeout")
            .map(|v| v.as_u64().map(Duration::from_secs).ok_or("invalid timeout"))
            .transpose()?
            .unwrap_or(limit);
        if timeout.is_zero() || timeout > limit {
            return Err("timeout outside configured limit");
        }
        let background = args
            .get("background")
            .map(|v| v.as_bool().ok_or("invalid background flag"))
            .transpose()?
            .unwrap_or(false);
        if background && !streams {
            return Err("background execution unavailable");
        }
        if !background && timeout > Duration::from_secs(FOREGROUND_MAX_TIMEOUT) {
            return Err("use an explicit background task for longer commands");
        }
        Ok(Self {
            command,
            cwd,
            background,
            timeout,
        })
    }
}
pub fn deadline_floor(args: &Value, limit: Duration) -> Option<Duration> {
    let plan = Plan::parse(args, limit, true).ok()?;
    (!plan.background).then_some(plan.timeout)
}
