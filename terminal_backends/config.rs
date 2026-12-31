//! Backend configuration helpers. Paths on remote hosts are lexical POSIX paths.
use super::terminal_scope::TerminalScope;
use std::{path::Path, str::FromStr};

pub fn parse_env_var<T: FromStr>(
    scope: &TerminalScope,
    key: &str,
    default: &str,
) -> Result<T, String> {
    scope.terminal_env(key, default).parse().map_err(|_| {
        format!("Invalid value for {key}. Check ~/.amateras/.env or terminal configuration.")
    })
}
pub fn home_profile_name(home: &Path, root: &Path) -> String {
    home.strip_prefix(root.join("profiles"))
        .ok()
        .filter(|p| p.components().count() == 1)
        .and_then(|p| p.file_name()?.to_str())
        .unwrap_or("default")
        .into()
}
pub fn profile_container_key(profile: &str) -> String {
    if profile == "default" {
        "default".into()
    } else {
        format!("profile:{profile}")
    }
}
pub fn is_windows_drive_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
}
pub fn is_host_cwd(path: &str) -> bool {
    path.starts_with("/Users/") || path.starts_with("/home/") || is_windows_drive_path(path)
}
fn host_path_key(path: &str) -> String {
    let mut s = path.replace('\\', "/");
    if is_windows_drive_path(&s) {
        s[..1].make_ascii_lowercase()
    }
    if s.len() > 3 {
        s.truncate(s.trim_end_matches('/').len())
    }
    s
}
pub fn translate_mounted_host_path(
    path: &str,
    host_root: &str,
    container_root: &str,
) -> Option<String> {
    let key = host_path_key(path);
    let root = host_path_key(host_root);
    if key.is_empty() || root.is_empty() || container_root.is_empty() {
        return None;
    }
    let mount = container_root.trim_end_matches('/');
    if key == root {
        return Some(if mount.is_empty() {
            "/".into()
        } else {
            mount.into()
        });
    }
    let tail = key.strip_prefix(&format!("{}/", root.trim_end_matches('/')))?;
    if tail.split('/').any(|s| s == "..") {
        return None;
    }
    Some(format!("{mount}/{tail}"))
}
pub fn is_unusable_container_cwd(cwd: &str, mounted_host: Option<&str>) -> bool {
    !cwd.is_empty()
        && (is_host_cwd(cwd)
            || !cwd.starts_with('/')
            || mounted_host.is_some_and(|m| host_path_key(m) == host_path_key(cwd)))
}
pub fn cwd_follows_host_mount(cwd: &str, mount: &str) -> bool {
    !cwd.is_empty()
        && !mount.is_empty()
        && cwd != mount
        && (is_unusable_container_cwd(cwd, None) || cwd == "/workspace")
}
pub fn is_container_backend(backend: &str) -> bool {
    backend == "docker"
}
pub fn lexical_path(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            ".." if absolute => {}
            _ => parts.push(p),
        }
    }
    if absolute {
        format!("/{}", parts.join("/"))
    } else if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}
pub fn plugin_sandbox_home(home: &str) -> Option<String> {
    let path = lexical_path(home);
    (path.starts_with('/') && path != "/" && !path.contains('\0')).then_some(path)
}
pub fn in_sandbox_home(cwd: &str, home: &str) -> bool {
    let cwd = lexical_path(cwd);
    plugin_sandbox_home(home).is_some_and(|h| cwd == h || cwd.starts_with(&format!("{h}/")))
}
pub fn coerce_ssh_remote_cwd(
    cwd: &str,
    backend: &str,
    subprocess_home: &str,
    real_home: &str,
    launch_dirs: &[String],
) -> String {
    if !backend.trim().eq_ignore_ascii_case("ssh") {
        return cwd.into();
    }
    let text = cwd.trim();
    if text.is_empty() {
        return "~".into();
    }
    if !text.starts_with('/') {
        return text.into();
    }
    let path = lexical_path(text);
    if launch_dirs.iter().any(|d| lexical_path(d) == path) {
        return "~".into();
    }
    let home = lexical_path(subprocess_home);
    if home.starts_with('/') && home != lexical_path(real_home) {
        if path == home {
            return "~".into();
        }
        if let Some(tail) = path.strip_prefix(&format!("{home}/")) {
            return format!("~/{tail}");
        }
    }
    text.into()
}

use super::{plugin::SandboxIdentity, streams::TerminalResult, workspace_paths::WorkspacePaths};
use crate::agent::terminal_env_provider::{
    Capabilities, Resources, Settings, SshEndpoint, BUILTINS,
};

pub fn parse_switch(value: &str) -> TerminalResult<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "y" | "on" | "1" => Ok(true),
        "false" | "no" | "n" | "off" | "0" => Ok(false),
        _ => Err("invalid terminal boolean"),
    }
}

pub fn verify_identity(
    scope: &TerminalScope,
    principal: Option<&SandboxIdentity>,
) -> TerminalResult<()> {
    match (scope.owner(), principal) {
        (None, None) => Ok(()),
        (Some(owner), Some(user))
            if owner.agent() == user.agent() && owner.tenant() == user.tenant() =>
        {
            Ok(())
        }
        _ => Err("terminal principal does not match profile"),
    }
}

fn numeric<T: FromStr>(scope: &TerminalScope, key: &str, default: &str) -> TerminalResult<T> {
    scope
        .terminal_env(key, default)
        .trim()
        .parse()
        .map_err(|_| "invalid numeric terminal setting")
}

/// Resolve a remote working directory without consulting the host's filesystem.
/// The remote home must come from the host's verified session, never HOME.
pub fn resolve_initial_cwd(
    scope: &TerminalScope,
    caps: &Capabilities,
    remote_home: Option<&str>,
) -> TerminalResult<String> {
    let name = scope.terminal_env("TERMINAL_ENV", "");
    let requested = scope.terminal_env("TERMINAL_CWD", "").trim();
    let fallback = match name {
        "local" => scope.home().to_str().ok_or("invalid profile home")?,
        "docker" => "/workspace",
        "ssh" => "~",
        _ => caps.default_cwd.as_deref().unwrap_or("/root"),
    };
    let cwd = if matches!(requested, "" | "." | "auto" | "cwd") {
        fallback
    } else {
        requested
    };
    if cwd.chars().any(char::is_control) {
        return Err("invalid terminal directory");
    }
    if name == "local" {
        let path = super::local::resolve_local_initial_cwd(cwd, None, scope.home(), |p| p.is_dir());
        return path.to_str().map(str::to_owned).ok_or("invalid local path");
    }
    if cwd.starts_with('~') && cwd != "~" && !cwd.starts_with("~/") {
        return Err("named remote home unsupported");
    }
    let home = remote_home.and_then(plugin_sandbox_home);
    if (cwd.starts_with('~') || !cwd.starts_with('/') && name == "ssh") && home.is_none() {
        return Err("remote home required");
    }
    if name == "ssh" {
        let mut paths = WorkspacePaths::new(scope);
        paths.remote_home = home.as_deref();
        let resolved = if cwd.starts_with(['~', '/']) {
            paths.resolve_ssh_path(cwd)
        } else {
            lexical_path(&format!(
                "{}/{cwd}",
                home.as_deref().ok_or("remote home required")?
            ))
        };
        return Ok(resolved);
    }
    if !caps.is_remote && !caps.is_container {
        return Err("plugin path policy required");
    }
    if cwd.starts_with('/') {
        return Ok(lexical_path(cwd));
    }
    let (root, tail) = if let Some(rest) = cwd.strip_prefix('~') {
        (home.as_deref().ok_or("remote home required")?, rest)
    } else {
        (fallback, cwd)
    };
    let path = lexical_path(&format!("{root}/{tail}"));
    if !in_sandbox_home(&path, root) {
        return Err("terminal path escapes working directory");
    }
    Ok(path)
}

pub fn resolve_settings(
    scope: &TerminalScope,
    task: &str,
    caps: &Capabilities,
    remote_home: Option<&str>,
) -> TerminalResult<Settings> {
    let name = scope.terminal_env("TERMINAL_ENV", "");
    if scope.bound_terminal_task().is_some_and(|id| id != task) {
        return Err("foreign terminal task");
    }
    if scope.owner().is_some() && (BUILTINS.contains(&name) || !caps.serves_hosted_scopes) {
        return Err("hosted sandbox provider required");
    }
    let ssh = if name == "ssh" {
        Some(SshEndpoint {
            host: scope.terminal_env("TERMINAL_SSH_HOST", "").into(),
            user: scope.terminal_env("TERMINAL_SSH_USER", "").into(),
            port: numeric(scope, "TERMINAL_SSH_PORT", "22")?,
        })
    } else {
        None
    };
    let resources = if caps.is_container {
        Some(Resources {
            cpu: numeric(scope, "TERMINAL_CONTAINER_CPU", "1")?,
            memory_mb: numeric(scope, "TERMINAL_CONTAINER_MEMORY", "5120")?,
            disk_mb: numeric(scope, "TERMINAL_CONTAINER_DISK", "51200")?,
            persistent: parse_switch(scope.terminal_env("TERMINAL_CONTAINER_PERSISTENT", "true"))?,
        })
    } else {
        None
    };
    let settings = Settings {
        task_id: task.into(),
        cwd: resolve_initial_cwd(scope, caps, remote_home)?,
        timeout: std::time::Duration::from_secs(numeric(scope, "TERMINAL_TIMEOUT", "180")?),
        image: (name == "docker")
            .then(|| scope.terminal_env("TERMINAL_DOCKER_IMAGE", "").to_owned()),
        resources,
        ssh,
    };
    settings.validate(name, caps)?;
    Ok(settings)
}

pub fn matches_container_backends(value: &str) -> bool {
    matches!(value, "docker" | "modal" | "daytona" | "vercel_sandbox")
}

crate::native::patterns::compiled!(WINDOWS_DRIVE_PATTERN, r#"^[A-Za-z]:[\\/]"#);
