//! Branch label for the CLI. Never starts a git process.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(5);
static CACHE: LazyLock<Mutex<HashMap<PathBuf, (Instant, String)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn read(path: &Path) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    Some(
        String::from_utf8_lossy(&data)
            .trim_start_matches('\u{feff}')
            .trim()
            .to_owned(),
    )
}

pub fn resolve_git_dir(start: &Path) -> Option<PathBuf> {
    for parent in start.ancestors() {
        let dir = parent.join(".git");
        if dir.is_dir() {
            return Some(dir);
        }
        if dir.is_file() {
            let pointer = read(&dir)?;
            let resolved = parent
                .join(pointer.strip_prefix("gitdir:")?.trim())
                .canonicalize()
                .ok()?;
            return resolved.is_dir().then_some(resolved);
        }
    }
    None
}

fn label(head: &str) -> String {
    if let Some(reference) = head.strip_prefix("ref:") {
        let name = reference.trim();
        name.strip_prefix("refs/heads/")
            .unwrap_or_else(|| name.rsplit('/').next().unwrap_or(""))
            .to_owned()
    } else if head.is_empty() {
        String::new()
    } else {
        format!("{}…", head.chars().take(8).collect::<String>())
    }
}

pub fn current_git_branch(cwd: Option<&Path>) -> String {
    let Ok(base) = cwd
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()
    else {
        return String::new();
    };
    let now = Instant::now();
    if let Ok(mut cache) = CACHE.lock() {
        cache.retain(|_, (stamp, _)| now.saturating_duration_since(*stamp) < TTL);
        if let Some((_, name)) = cache.get(&base) {
            return name.clone();
        }
    }
    let name = resolve_git_dir(&base)
        .and_then(|dir| read(&dir.join("HEAD")))
        .map(|head| label(&head))
        .unwrap_or_default();
    if let Ok(mut cache) = CACHE.lock() {
        cache.insert(base, (now, name.clone()));
    }
    name
}

pub const TTL_SECONDS: f64 = 5.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_preserve_branch_hierarchy() {
        assert_eq!(label("ref: refs/heads/fix/a"), "fix/a");
        assert_eq!(label("ref: refs/tags/v7"), "v7");
        assert_eq!(label("1234567890"), "12345678…");
        assert_eq!(label(""), "");
    }

    #[test]
    fn linked_worktree_head_is_cached() {
        let dir = std::env::temp_dir().join(format!("amateras-head-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::create_dir(dir.join("private")).unwrap();
        std::fs::write(dir.join(".git"), "\u{feff}gitdir: private\n").unwrap();
        let head = dir.join("private/HEAD");
        std::fs::write(&head, "ref: refs/heads/local\n").unwrap();
        assert_eq!(current_git_branch(Some(&dir)), "local");
        std::fs::remove_file(head).unwrap();
        assert_eq!(current_git_branch(Some(&dir)), "local");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
