//! Per-profile repository discovery for worktree maintenance.
use crate::amateras_constants::get_amateras_home;
use crate::utils::files::{atomic_json_write, read_json_or_empty};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    time::Duration,
};

pub fn registry_path() -> Result<PathBuf, String> {
    Ok(get_amateras_home()?.join("worktree_repos.json"))
}

fn read(path: &Path) -> Vec<PathBuf> {
    read_json_or_empty(path)
        .get("repos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn present(repo: &Path) -> bool {
    repo.join(".git").exists()
}

pub fn registered_repos_at(path: &Path) -> Vec<PathBuf> {
    read(path).into_iter().filter(|r| present(r)).collect()
}

pub fn registered_repos() -> Vec<PathBuf> {
    registry_path()
        .map(|p| registered_repos_at(&p))
        .unwrap_or_default()
}

fn record_at<G>(
    path: &Path,
    root: &Path,
    lock: impl FnOnce(&Path, Duration) -> io::Result<G>,
) -> io::Result<()> {
    if root.as_os_str().is_empty() {
        return Ok(());
    }
    let repo = root.canonicalize()?;
    let _guard = lock(
        &path.with_file_name("worktree_repos.json.lock"),
        Duration::from_secs(5),
    )?;
    if path.is_symlink() {
        return Err(io::Error::other("worktree registry must be a local file"));
    }
    let current = read(path);
    let mut seen = HashSet::new();
    let mut kept: Vec<_> = current
        .iter()
        .filter(|r| present(r) && seen.insert(r.to_path_buf()))
        .cloned()
        .collect();
    if !seen.contains(&repo) {
        kept.push(repo);
    }
    if kept != current {
        if kept.iter().any(|p| p.to_str().is_none()) {
            return Err(io::Error::other(
                "repository path cannot be represented in JSON",
            ));
        }
        atomic_json_write(path, &json!({"version": 1, "repos": kept}))?;
    }
    Ok(())
}

/// Supply the local cross-process file lock. Its returned guard releases on drop.
/// Registration failure must never abort worktree creation.
pub fn record_worktree_repo<G>(root: &Path, lock: impl FnOnce(&Path, Duration) -> io::Result<G>) {
    if let Ok(path) = registry_path() {
        let _ = record_at(&path, root, lock);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn prunes_missing_entries_and_deduplicates_under_lock() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("amateras-wt-registry-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("worktree_repos.json");
        assert!(registered_repos_at(&path).is_empty());
        assert!(!path.exists());
        let repo = dir.canonicalize()?;
        fs::write(repo.join(".git"), "")?;
        atomic_json_write(
            &path,
            &json!({"repos":[repo, dir.join("old"), repo, 1, ""]}),
        )?;
        let before = fs::read(&path)?;
        assert!(record_at(&path, &dir, |_, _| Err::<(), _>(io::Error::other("busy"))).is_err());
        assert_eq!(before, fs::read(&path)?);
        record_at(&path, &dir, |key, timeout| {
            assert!(key.ends_with("worktree_repos.json.lock"));
            assert_eq!(timeout, Duration::from_secs(5));
            Ok(())
        })?;
        assert_eq!(read(&path), vec![repo]);
        fs::remove_file(dir.join(".git"))?;
        assert!(registered_repos_at(&path).is_empty());
        fs::remove_dir_all(dir)
    }
}
