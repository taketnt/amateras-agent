//! A host captures one scope per session. Resolving a scope never changes
//! the process directory or reads another session's environment.
use std::path::{Path, PathBuf};

#[derive(Default, Clone, Debug)]
pub struct RuntimeCwd {
    pub session: Option<PathBuf>,
    pub terminal: Option<PathBuf>,
    pub launch: Option<PathBuf>,
    pub install_root: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContextDirectory {
    pub path: PathBuf,
    pub suppressed: bool,
}

impl RuntimeCwd {
    pub fn local(terminal: Option<PathBuf>, install_root: Option<PathBuf>) -> Self {
        Self {
            launch: std::env::current_dir().ok(),
            terminal,
            install_root,
            home: std::env::var_os("HOME").map(PathBuf::from),
            session: None,
        }
    }
    pub fn scoped_session_cwd(&self) -> Option<&Path> {
        self.session
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
    }
    pub fn with_session(&self, session: Option<PathBuf>) -> Self {
        Self {
            session,
            ..self.clone()
        }
    }
    fn existing_dir(&self, path: &Path) -> Option<PathBuf> {
        if path.as_os_str().is_empty() {
            return None;
        }
        let path = if let Ok(rel) = path.strip_prefix("~") {
            self.home.as_ref()?.join(rel)
        } else if path.is_absolute() {
            path.to_owned()
        } else {
            self.launch.as_ref()?.join(path)
        };
        if !path.is_absolute() {
            return None;
        }
        path.canonicalize().ok().filter(|p| p.is_dir())
    }
    pub fn resolve_agent_cwd(&self) -> Option<PathBuf> {
        [
            self.scoped_session_cwd(),
            self.terminal.as_deref(),
            self.launch.as_deref(),
        ]
        .into_iter()
        .flatten()
        .find_map(|p| self.existing_dir(p))
    }
    pub fn resolve_context_cwd(&self, include_session: bool) -> Option<PathBuf> {
        if include_session {
            if let Some(p) = self.scoped_session_cwd() {
                return self.existing_dir(p);
            }
        }
        self.existing_dir(self.terminal.as_deref()?)
    }
    pub fn context_directory(
        &self,
        include_session: bool,
        allow_install: bool,
    ) -> Option<ContextDirectory> {
        if let Some(path) = self.resolve_context_cwd(include_session) {
            return Some(ContextDirectory {
                path,
                suppressed: false,
            });
        }
        let path = self.existing_dir(self.launch.as_deref()?)?;
        let suppressed = !allow_install
            && self
                .install_root
                .as_deref()
                .and_then(|p| self.existing_dir(p))
                .is_some_and(|root| path.starts_with(root));
        Some(ContextDirectory { path, suppressed })
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_CWD", InputType::Text, None)]
};
