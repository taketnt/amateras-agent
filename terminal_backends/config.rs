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
    matches!(backend, "docker" | "modal" | "daytona" | "vercel_sandbox")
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
