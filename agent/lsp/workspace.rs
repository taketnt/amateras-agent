//! Do not cache trust decisions between calls.
use std::{
    collections::HashSet,
    env, fs,
    path::{Component, Path, PathBuf},
};
fn home() -> Option<PathBuf> {
    env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
pub fn normalize_path(path: &Path) -> PathBuf {
    let path = path
        .strip_prefix("~")
        .ok()
        .and_then(|p| home().map(|h| h.join(p)))
        .unwrap_or_else(|| path.to_owned());
    let mut out = PathBuf::new();
    for c in env::current_dir()
        .unwrap_or_default()
        .join(path)
        .components()
    {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => out.push(c),
        }
    }
    out
}
fn start_dir(path: &Path) -> PathBuf {
    let mut p = normalize_path(path);
    if p.is_file() {
        p.pop();
    }
    p
}
fn same(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(l), Ok(r)) = (a.metadata(), b.metadata()) {
            if l.ino() != 0 {
                return (l.dev(), l.ino()) == (r.dev(), r.ino());
            }
        }
    }
    b.canonicalize().is_ok_and(|p| p == a)
}
pub fn is_shared_root(root: &Path) -> bool {
    let (Ok(path), Some(user)) = (root.canonicalize(), home()) else {
        return true;
    };
    if user.canonicalize().map_or(true, |u| u.starts_with(&path)) {
        return true;
    }
    let default = user.join(".amateras");
    let profiles = default.join("profiles");
    let mut bases = vec![default];
    if let Some(p) = env::var_os("AMATERAS_HOME") {
        bases.push(p.into());
    }
    if let Ok(entries) = fs::read_dir(&profiles) {
        bases.extend(entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    } else if let Ok(rest) = path.strip_prefix(&profiles) {
        if let Some(c) = rest.components().next() {
            bases.push(profiles.join(c));
        }
    }
    bases.iter().any(|p| {
        same(&path, p) || same(&path, &p.join("cache")) || same(&path, &p.join("cache/scratch"))
    })
}
pub fn find_git_worktree(path: &Path) -> Option<PathBuf> {
    let start = start_dir(path);
    let found = start
        .ancestors()
        .take(64)
        .find(|d| d.join(".git").exists())?;
    (!is_shared_root(found)).then(|| found.to_owned())
}
pub fn is_inside_workspace(path: &Path, root: &Path) -> bool {
    if root.as_os_str().is_empty() || path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let Ok(root) = normalize_path(root).canonicalize() else {
        return false;
    };
    for p in normalize_path(path).ancestors() {
        match p.symlink_metadata() {
            Ok(_) => return p.canonicalize().is_ok_and(|v| v.starts_with(&root)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            _ => return false,
        }
    }
    false
}
pub fn nearest_root(
    path: &Path,
    markers: &[&str],
    excludes: &[&str],
    ceiling: Option<&Path>,
) -> Option<PathBuf> {
    let ceiling = ceiling.map(normalize_path);
    for dir in start_dir(path).ancestors().take(64) {
        if excludes.iter().any(|m| dir.join(m).exists()) {
            return None;
        }
        if !dir.join("__init__.py").exists() && markers.iter().any(|m| dir.join(m).exists()) {
            return Some(dir.into());
        }
        if Some(dir) == ceiling.as_deref() {
            break;
        }
    }
    None
}
pub fn resolve_workspace_for_file(path: &Path, cwd: Option<&Path>) -> Option<PathBuf> {
    cwd.map(Path::to_owned)
        .or_else(|| env::current_dir().ok())
        .and_then(|p| find_git_worktree(&p))
        .filter(|root| is_inside_workspace(path, root))
        .or_else(|| find_git_worktree(path).filter(|root| is_inside_workspace(path, root)))
}
pub fn operator_workspace_roots(agent_cwd: Option<&Path>, cron_session: bool) -> HashSet<PathBuf> {
    if env::var_os("AMATERAS_KANBAN_TASK").is_some_and(|s| !s.is_empty()) {
        return HashSet::new();
    }
    let cwd = env::current_dir().ok();
    [cwd.as_deref(), agent_cwd.filter(|_| !cron_session)]
        .into_iter()
        .flatten()
        .filter_map(find_git_worktree)
        .collect()
}
pub fn is_trusted_workspace(root: &Path, trusted: &[PathBuf], operator: &HashSet<PathBuf>) -> bool {
    trusted.iter().any(|p| is_inside_workspace(root, p))
        || find_git_worktree(root)
            .is_some_and(|p| operator.contains(&p) && is_inside_workspace(root, &p))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};

pub const WORKSPACE_CACHE_CAP: usize = 512;
pub const MAX_WALK: usize = 64;
