//! Local-only worktree planning and guarded Git observations.
use super::worktree_retention::{hidden_index_edits, RetentionHost};
use std::{
    collections::BTreeSet,
    io,
    path::{Component, Path, PathBuf},
    time::Duration,
};

pub const PROTECTED_BRANCHES: &[&str] = &["main", "master", "develop", "dev", "trunk"];

pub fn kanban(name: &str) -> bool {
    name.strip_prefix("t_").is_some_and(|tail| {
        !tail.is_empty()
            && tail
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub fn prune_tier_hours(name: &str, hours: f64) -> f64 {
    if name.starts_with("amateras-") || name.starts_with("subagent-") {
        hours
    } else {
        hours * 3.0
    }
}

pub fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| match part {
            Component::Normal(n) => n.to_str().is_some_and(|s| {
                !s.eq_ignore_ascii_case(".git")
                    && !s.contains(['\\', ':'])
                    && !s.chars().any(char::is_control)
            }),
            _ => false,
        })
}

pub fn worktreeinclude_entries(text: &str) -> Vec<PathBuf> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.starts_with('#') && safe_relative(Path::new(s)))
        .map(PathBuf::from)
        .collect()
}

pub fn managed_path(root: &Path, path: &Path) -> bool {
    root.is_absolute()
        && path.parent().is_some_and(|p| p == root.join(".worktrees"))
        && path
            .file_name()
            .is_some_and(|s| safe_relative(Path::new(s)))
        && !path.components().any(|c| matches!(c, Component::ParentDir))
}

pub fn resolve_worktree_base<'a>(
    upstream: Option<&'a str>,
    origin_head: Option<&'a str>,
    sync: bool,
) -> &'a str {
    if sync {
        for r in [upstream, origin_head].into_iter().flatten() {
            let r = r.trim().trim_start_matches("refs/remotes/");
            if r.contains('/')
                && !r.starts_with('-')
                && !r.contains("..")
                && r.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
            {
                return r;
            }
        }
    }
    "HEAD"
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatePlan {
    pub path: PathBuf,
    pub branch: String,
    pub base: String,
    pub lock_reason: String,
}

pub fn setup_worktree(
    root: &Path,
    label: &str,
    nonce: &str,
    upstream: Option<&str>,
    sync: bool,
) -> io::Result<CreatePlan> {
    let mut cleaned = String::new();
    let mut invalid = false;
    for c in label.chars() {
        if c.is_ascii_alphanumeric() || "._-".contains(c) {
            cleaned.push(c);
            invalid = false;
        } else if !invalid {
            cleaned.push('-');
            invalid = true;
        }
    }
    let mut name: String = cleaned
        .trim_matches(['-', '.', '_'])
        .chars()
        .take(40)
        .collect();
    if name.is_empty() {
        if nonce.len() != 8 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        name = format!("amateras-{nonce}");
    }
    let path = root.join(".worktrees").join(&name);
    if !managed_path(root, &path)
        || name.contains("..")
        || name.ends_with(".lock")
        || name.ends_with('.')
        || kanban(&name)
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(CreatePlan {
        path,
        branch: format!("amateras/{name}"),
        base: resolve_worktree_base(upstream, None, sync).into(),
        lock_reason: format!("amateras pid={}", std::process::id()),
    })
}

pub fn dirty_split(host: &impl RetentionHost, path: &Path) -> io::Result<(bool, Vec<String>)> {
    let output = host.git(
        path,
        &["status", "--porcelain", "-z", "--untracked-files=all"],
        &[],
        Duration::from_secs(10),
    )?;
    let mut tracked = false;
    let mut untracked = Vec::new();
    for row in output.split('\0').filter(|s| !s.is_empty()) {
        if let Some(p) = row.strip_prefix("?? ") {
            if !safe_relative(Path::new(p)) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            untracked.push(p.to_owned());
        } else {
            tracked = true;
        }
    }
    Ok((
        tracked || !hidden_index_edits(host, path)?.is_empty(),
        untracked,
    ))
}

pub fn worktree_has_unpushed_commits(host: &impl RetentionHost, path: &Path) -> bool {
    let git = |args: &[&str]| host.git(path, args, &[], Duration::from_secs(10));
    let Ok(remotes) = git(&["for-each-ref", "--format=%(refname)", "refs/remotes"]) else {
        return true;
    };
    let base = if !remotes.trim().is_empty() {
        "--remotes"
    } else if git(&["rev-parse", "--verify", "refs/heads/main"]).is_ok() {
        "refs/heads/main"
    } else if git(&["rev-parse", "--verify", "refs/heads/master"]).is_ok() {
        "refs/heads/master"
    } else {
        return true;
    };
    !git(&[
        "log",
        "--no-show-signature",
        "--oneline",
        "HEAD",
        "--not",
        base,
    ])
    .is_ok_and(|s| s.trim().is_empty())
}

/// Host captures these facts atomically. fingerprint covers worktree bytes,
/// untracked paths and metadata. staged identifies the exact index snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub path: PathBuf,
    pub branch: String,
    pub head: String,
    pub staged: String,
    pub fingerprint: String,
    pub mtime: f64,
    pub activity: f64,
    pub size_mb: Option<u64>,
    pub tracked_dirty: bool,
    pub untracked: Vec<(PathBuf, u64)>,
    pub merged: bool,
    pub pushed_exact: bool,
    pub live_pids: BTreeSet<u32>,
    pub locked: bool,
    pub pinned: bool,
    pub complete: bool,
    pub blocker: Option<String>,
}

impl Tree {
    pub fn name(&self) -> &str {
        self.path.file_name().and_then(|s| s.to_str()).unwrap_or("")
    }

    pub fn protected(&self, root: &Path) -> Option<&str> {
        if !managed_path(root, &self.path)
            || !self.complete
            || self.head.is_empty()
            || self.staged.is_empty()
            || self.fingerprint.is_empty()
            || !self.mtime.is_finite()
            || !self.activity.is_finite()
        {
            return Some("unverified worktree");
        }
        if kanban(self.name()) {
            return Some("kanban task tree");
        }
        if self.pinned {
            return Some("resumable session");
        }
        if self.locked || !self.live_pids.is_empty() {
            return Some("in use");
        }
        if PROTECTED_BRANCHES.contains(&self.branch.as_str()) {
            return Some("protected branch");
        }
        self.blocker.as_deref()
    }
}

pub fn lookup_preserve_reasons(key: &str) -> Option<&'static str> {
    match key {
        "dirty" => Some("uncommitted changes"),
        "unpushed" => Some("unpushed commits"),
        _ => None,
    }
}

pub const ORDERED_REMOTE_TRUNK_CANDIDATES: &[&str] =
    &["origin/HEAD", "origin/main", "origin/master"];

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        jobs,
    }
    Job {
        origin,
        workdir,
    }
}

pub const PACK_SPRAWL_THRESHOLD: usize = 15;
pub const REPACK_TIMEOUT: usize = 1800;
pub const REPACK_MIN_INTERVAL: usize = 6 * 3600;
pub const WORKTREE_MERGE_CACHE_MAX: usize = 1000;

crate::native::inputs::selectors! {
    @module membership;
    Names {
        origin ["origin"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Origin {
        chat_id || "",
        platform || "",
    }
}

crate::native::inputs::normalized! {
    Origin {
        platform_lower ["platform"] lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_relative_includes() {
        assert_eq!(
            worktreeinclude_entries("# hidden\n../x\n.git/config\nlib/data"),
            [PathBuf::from("lib/data")]
        );
        assert_eq!(prune_tier_hours("manual", 24.0), 72.0);
        assert_eq!(prune_tier_hours("subagent-a", 24.0), 24.0);
        assert_eq!(
            resolve_worktree_base(Some("origin/main"), None, false),
            "HEAD"
        );
        assert!(kanban("t_02abc"));
    }
}
