//! Resolve paths against an explicit task snapshot. Remote paths never use
//! the local filesystem, even when no remote home is available.
use super::{
    config::{is_container_backend, lexical_path, plugin_sandbox_home},
    terminal_scope::TerminalScope,
};
use std::path::{Path, PathBuf};

pub struct WorkspacePaths<'a> {
    pub scope: &'a TerminalScope,
    pub recorded: Option<&'a str>,
    pub task_cwd: Option<&'a str>,
    pub remote_home: Option<&'a str>,
    pub process_cwd: Option<&'a str>,
    pub plugin_container: bool,
}
fn anchor(s: &str) -> bool {
    !matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "" | "." | "./" | "cwd" | "auto"
    )
}
pub fn ssh_path_escapes_home(path: &str) -> bool {
    path.starts_with('~')
        && path
            .split_once('/')
            .is_some_and(|(_, tail)| tail == ".." || tail.starts_with("../"))
}
fn local_path(s: &str) -> Result<String, String> {
    let mut base = PathBuf::new();
    for c in Path::new(s).components() {
        match c {
            std::path::Component::CurDir => continue,
            std::path::Component::ParentDir => {
                base.pop();
            }
            _ => {
                base.push(c);
                match std::fs::canonicalize(&base) {
                    Ok(resolved) => base = resolved,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
    }
    base.into_os_string()
        .into_string()
        .map_err(|_| "Invalid workspace path".into())
}
impl<'a> WorkspacePaths<'a> {
    pub fn new(scope: &'a TerminalScope) -> Self {
        Self {
            scope,
            recorded: None,
            task_cwd: None,
            remote_home: None,
            process_cwd: None,
            plugin_container: false,
        }
    }
    fn backend(&self) -> &str {
        self.scope.terminal_env("TERMINAL_ENV", "local")
    }
    pub fn container_backend_for_task(&self) -> Option<&str> {
        (self.scope.owner().is_some()
            || is_container_backend(self.backend())
            || self.plugin_container)
            .then(|| self.backend())
    }
    fn candidates(&self) -> impl Iterator<Item = &str> {
        [
            self.recorded,
            self.task_cwd,
            Some(self.scope.terminal_env("TERMINAL_CWD", "")),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| anchor(s))
    }
    fn expand_tilde(&self, path: &str) -> Result<String, String> {
        if !path.starts_with('~') {
            return Ok(path.into());
        }
        if path != "~" && !path.starts_with("~/") {
            return Err("Named user path unsupported".into());
        }
        let home = if self.container_backend_for_task().is_some() {
            self.remote_home
                .and_then(plugin_sandbox_home)
                .ok_or("Sandbox home unavailable")?
        } else {
            self.scope.home().to_str().ok_or("Invalid home")?.to_owned()
        };
        Ok(format!("{home}{}", &path[1..]))
    }
    pub fn resolve_ssh_path(&self, path: &str) -> String {
        let mut path = path.trim().to_string();
        if !path.starts_with(['~', '/']) {
            let root = self
                .candidates()
                .find(|s| s.starts_with(['~', '/']))
                .unwrap_or("~");
            path = format!("{root}/{path}");
        }
        if path == "~" || path.starts_with("~/") {
            if let Some(home) = self.remote_home.filter(|h| h.starts_with('/')) {
                path = format!("{home}{}", &path[1..])
            }
        }
        if path.starts_with('~') {
            let (head, tail) = path.split_once('/').unwrap_or((&path, ""));
            let tail = lexical_path(tail);
            if tail == "." {
                head.into()
            } else {
                format!("{head}/{tail}")
            }
        } else {
            lexical_path(&path)
        }
    }
    pub fn resolve_base_dir(&self) -> Result<String, String> {
        if self.backend() == "ssh" {
            return Ok(self.resolve_ssh_path("."));
        }
        if self.backend() != "local" && self.container_backend_for_task().is_none() {
            return Err("Unknown terminal backend".into());
        }
        for candidate in self.candidates() {
            let Ok(path) = self.expand_tilde(candidate) else {
                continue;
            };
            if self.container_backend_for_task().is_some() {
                if path.starts_with('/') {
                    return Ok(lexical_path(&path));
                }
            } else if Path::new(&path).is_absolute() {
                return local_path(&path);
            }
        }
        if self.container_backend_for_task().is_some() {
            return Err("Unknown sandbox working directory".into());
        }
        let cwd = self
            .process_cwd
            .or_else(|| self.scope.home().to_str())
            .ok_or("Missing working directory")?;
        if !Path::new(cwd).is_absolute() {
            return Err("Expected absolute working directory".into());
        }
        local_path(cwd)
    }
    pub fn resolve_path_for_task(&self, path: &str) -> Result<String, String> {
        if path.contains('\0') {
            return Err("Invalid path".into());
        }
        if self.backend() == "ssh" {
            return Ok(self.resolve_ssh_path(path));
        }
        let path = self.expand_tilde(path)?;
        if self.container_backend_for_task().is_some() {
            if path.starts_with('/') {
                return Ok(lexical_path(&path));
            }
            return Ok(lexical_path(&format!(
                "{}/{path}",
                self.resolve_base_dir()?
            )));
        }
        if self.backend() != "local" {
            return Err("Unsupported terminal backend".into());
        }
        if Path::new(&path).is_absolute() {
            local_path(&path)
        } else {
            local_path(&format!("{}/{path}", self.resolve_base_dir()?))
        }
    }
    /// Resolve the parent but leave a final symlink itself intact.
    pub fn resolve_entry_for_task(&self, path: &str) -> Result<String, String> {
        if path.contains('\0') {
            return Err("Invalid path".into());
        }
        let (parent, name) = path.rsplit_once('/').unwrap_or((".", path));
        if matches!(name, "" | "." | "..") || (parent == "." && name.starts_with('~')) {
            return self.resolve_path_for_task(path);
        }
        let base = self.resolve_path_for_task(if parent.is_empty() { "/" } else { parent })?;
        Ok(format!("{}/{name}", base.trim_end_matches('/')))
    }
    pub fn path_resolution_warning(&self, path: &str, resolved: &str) -> Option<String> {
        if path.starts_with(['~', '/']) {
            return None;
        }
        let root = self.resolve_base_dir().ok()?;
        if resolved == root
            || resolved.starts_with(&format!("{}/", root.trim_end_matches('/')))
                && !ssh_path_escapes_home(resolved)
        {
            return None;
        }
        Some(format!(
            "Relative path {path:?} resolves outside workspace {root:?} to {resolved:?}."
        ))
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_ENV", InputType::Text, None)]
};

pub const ORDERED_ENV_CLASS_NAME_HINTS: &[&str] = &["local", "ssh", "docker", "modal", "daytona"];

crate::native::inputs::fields! {
    @module runtime_inputs;
    Overrides {
        cwd,
    }
}
