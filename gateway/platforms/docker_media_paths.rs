//! Translate only owner-approved Docker mounts. Stage data through a host-pinned descriptor.
use crate::terminal_backends::{
    docker_mount_guard::host_cwd_mount_refusal, path_utils::sanitize_task_id_for_path,
};
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::Arc,
};
pub fn valid_workspace_key(key: &str) -> bool {
    key.len() == 16 && key.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'))
}
#[derive(Default)]
pub struct DockerScope {
    pub profile: String,
    pub session: String,
    pub shared: String,
    pub workspace_key: String,
    pub sandbox: PathBuf,
    pub persistent: bool,
    pub mount_cwd: bool,
    pub bound_task: Option<String>,
    pub mounts: Vec<(PathBuf, PathBuf)>,
    pub homes: Vec<PathBuf>,
    pub users: Vec<PathBuf>,
}
fn normal(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|p| matches!(p, Component::RootDir | Component::Normal(_)))
}
impl DockerScope {
    pub fn sandbox_dir_candidates(&self) -> Vec<String> {
        let mut names = Vec::new();
        let base = if self.profile.is_empty() {
            "default"
        } else {
            self.profile.as_str()
        };
        if !self.shared.trim().is_empty() {
            names.push(sanitize_task_id_for_path(&format!(
                "shared:{}",
                self.shared.trim()
            )));
        } else if self.mount_cwd && valid_workspace_key(&self.workspace_key) {
            names.push(sanitize_task_id_for_path(&format!(
                "{base}:ws:{}",
                self.workspace_key
            )));
        }
        if base != "default" {
            names.push(sanitize_task_id_for_path(base));
        }
        names.push("default".into());
        if !self.session.is_empty() {
            names.push(sanitize_task_id_for_path(&format!(
                "session:{}",
                self.session
            )));
        }
        names
    }
    /// Host supplies the workspace identity check and ownership verification for legacy roots.
    pub fn docker_media_mounts(
        &self,
        candidate: &Path,
        cwd: Option<&Path>,
        task: Option<&str>,
        authorized: impl Fn(&Path, &str) -> bool,
    ) -> Vec<(PathBuf, PathBuf)> {
        if !normal(candidate)
            || candidate.starts_with("/root/.amateras")
            || self
                .bound_task
                .as_deref()
                .is_some_and(|id| task != Some(id))
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut explicit = Vec::new();
        for (host, dest) in &self.mounts {
            if normal(dest) && candidate.starts_with(dest) {
                explicit.push((host, dest));
            }
        }
        if let Some((host, dest)) = explicit
            .into_iter()
            .max_by_key(|(_, d)| d.components().count())
        {
            if normal(host) && authorized(host, &self.workspace_key) {
                out.push((host.clone(), dest.clone()));
            }
            return out;
        }
        if !self.persistent {
            return out;
        }
        let (leaf, dest) = if candidate.starts_with("/workspace") {
            ("workspace", "/workspace")
        } else if candidate.starts_with("/root") {
            ("home", "/root")
        } else {
            return out;
        };
        if self.mount_cwd && leaf == "workspace" {
            if let Some(path) = cwd {
                if normal(path)
                    && host_cwd_mount_refusal(path, &self.homes, &self.users).is_none()
                    && authorized(path, &self.workspace_key)
                {
                    if let Ok(real) = path.canonicalize() {
                        out.push((real, PathBuf::from(dest)));
                    }
                }
            }
            if !valid_workspace_key(&self.workspace_key) && !out.is_empty() {
                return out;
            }
        }
        if !normal(&self.sandbox) {
            return out;
        }
        let Ok(base) = self.sandbox.join("docker").canonicalize() else {
            return out;
        };
        let own_only =
            self.mount_cwd && leaf == "workspace" && !valid_workspace_key(&self.workspace_key);
        for name in
            self.sandbox_dir_candidates()
                .into_iter()
                .take(if own_only { 1 } else { usize::MAX })
        {
            let path = base.join(name).join(leaf);
            if path.is_dir()
                && path.canonicalize().ok().as_ref() == Some(&path)
                && authorized(&path, &self.workspace_key)
            {
                out.push((path, PathBuf::from(dest)));
            }
        }
        out
    }
}
/// The host opens beneath a validated mount without following links and checks identity.
pub trait PinnedSource {
    fn open_pinned(&self, path: &Path) -> Option<File>;
}
pub fn read_pinned_media(
    host: &dyn PinnedSource,
    path: &Path,
    max_bytes: usize,
) -> Option<Vec<u8>> {
    if !normal(path) {
        return None;
    }
    let file = host.open_pinned(path)?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > max_bytes as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= max_bytes && bytes.len() as u64 == meta.len()).then_some(bytes)
}
#[derive(Default)]
pub struct StagedMedia {
    pub pinned: BTreeMap<PathBuf, Arc<[u8]>>,
    pub dropped: Vec<PathBuf>,
}
pub fn stage_docker_media(
    host: &dyn PinnedSource,
    paths: &[PathBuf],
    per_file: usize,
    mut remaining: usize,
) -> StagedMedia {
    let mut out = StagedMedia::default();
    for path in paths {
        if out.pinned.contains_key(path) || out.dropped.contains(path) {
            continue;
        }
        if let Some(bytes) = read_pinned_media(host, path, per_file.min(remaining)) {
            remaining -= bytes.len();
            out.pinned.insert(path.clone(), bytes.into());
        } else {
            out.dropped.push(path.clone());
        }
    }
    out
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "TERMINAL_DOCKER_MOUNT_CWD_TO_WORKSPACE",
        InputType::Flag,
        None,
    )]
};

crate::native::patterns::compiled!(WORKSPACE_KEY_PATTERN, r#"\A(?:^[0-9a-f]{16}$)\z"#);
