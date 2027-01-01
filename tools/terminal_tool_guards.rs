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

pub fn matches_git_plain_global_options(value: &str) -> bool {
    matches!(
        value,
        "--no-pager"
            | "-P"
            | "-p"
            | "--paginate"
            | "--bare"
            | "--no-replace-objects"
            | "--literal-pathspecs"
    )
}

pub fn matches_package_plain_options(value: &str) -> bool {
    matches!(
        value,
        "-q" | "--quiet"
            | "-y"
            | "--yes"
            | "-g"
            | "--global"
            | "-v"
            | "--verbose"
            | "--no-cache"
            | "--no-cache-dir"
            | "--no-input"
            | "--disable-pip-version-check"
    )
}

pub fn matches_log_followers(value: &str) -> bool {
    matches!(
        value,
        "tail"
            | "docker"
            | "docker-compose"
            | "podman"
            | "nerdctl"
            | "kubectl"
            | "oc"
            | "journalctl"
    )
}

pub fn matches_transparent_prefixes(value: &str) -> bool {
    matches!(
        value,
        "time" | "then" | "do" | "else" | "elif" | "if" | "while" | "until" | "!" | "env"
    )
}

pub fn matches_compose_value_flags(value: &str) -> bool {
    matches!(
        value,
        "-f" | "--file"
            | "-p"
            | "--project-name"
            | "--project-directory"
            | "--profile"
            | "--env-file"
    )
}

pub const ORDERED_EXECUTABLE_SUBSTITUTION_MARKERS: &[&str] = &["$(", "`", "<(", ">("];

pub fn matches_vite_launchers(value: &str) -> bool {
    matches!(
        value,
        "npx" | "bunx" | "pnpx" | "npm" | "pnpm" | "yarn" | "bun" | "exec" | "dlx" | "x"
    )
}

pub fn prefix_system_bin_dirs(value: &str) -> bool {
    [
        "/bin/",
        "/sbin/",
        "/usr/bin/",
        "/usr/sbin/",
        "/usr/local/bin/",
        "/opt/homebrew/bin/",
    ]
    .iter()
    .any(|part| value.starts_with(part))
}

pub fn matches_sudo_flags(value: &str) -> bool {
    matches!(value, "-E" | "-H" | "-n" | "-k" | "-S" | "-b")
}

pub fn matches_docker_report_subcommands(value: &str) -> bool {
    matches!(
        value,
        "ps" | "port" | "config" | "images" | "version" | "ls" | "inspect"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        output => "",
    }
}

pub const MAX_EXCUSABLE_SEGMENTS: usize = 2000;

crate::native::inputs::selectors! {
    @module membership;
    Rest {
        foreach ["foreach"],
        logs ["logs"],
    }
}
