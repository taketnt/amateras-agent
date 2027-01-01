//! Read-only local inventory. A verdict alone never authorizes removal.
use super::{
    worktree_ops::{managed_path, Tree, PROTECTED_BRANCHES},
    worktree_retention::RetentionHost,
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, io, path::Path, time::Duration};

pub fn classify_tree<'a>(root: &Path, t: &'a Tree) -> (&'static str, &'a str) {
    if let Some(reason) = t.protected(root) {
        ("keep", reason)
    } else if t.tracked_dirty {
        ("keep", "tracked changes")
    } else if !t.merged && !t.pushed_exact {
        ("keep", "unpushed commits")
    } else if !t.merged {
        ("reap-keep-branch", "pushed to origin; branch kept")
    } else if !t.untracked.is_empty() {
        ("reap-archive", "archive untracked files")
    } else {
        ("reap", "clean and merged")
    }
}

pub fn audit_worktrees(
    root: &Path,
    trees: &[Tree],
    now: f64,
    older_than: Option<f64>,
) -> Vec<Value> {
    let mut records = Vec::new();
    for t in trees.iter().filter(|t| managed_path(root, &t.path)) {
        let age = (now - t.mtime) / 86400.0;
        let (verdict, reason) =
            if !age.is_finite() || older_than.is_some_and(|v| !v.is_finite() || age < v) {
                ("keep", "younger than threshold")
            } else {
                classify_tree(root, t)
            };
        records.push(json!({"name":t.name(),"path":t.path,"branch":t.branch,
            "age_days":age,"size_mb":t.size_mb,"verdict":verdict,"reason":reason,
            "untracked":t.untracked.iter().map(|p| &p.0).collect::<Vec<_>>()}));
    }
    records.sort_by_key(|r| std::cmp::Reverse(r["size_mb"].as_u64()));
    records
}

pub fn audit_external_trees(root: &Path, trees: &[Tree]) -> Vec<Value> {
    trees
        .iter()
        .filter(|t| t.path != root && !managed_path(root, &t.path))
        .map(|t| {
            json!({"path":t.path,"branch":t.branch,"locked":t.locked,
            "prunable":false,"reason":"external worktree"})
        })
        .collect()
}

pub fn classify_branch(
    name: &str,
    active: bool,
    merged: bool,
    ahead: Option<u64>,
    cherry: Option<&str>,
) -> (&'static str, &'static str) {
    if active || PROTECTED_BRANCHES.contains(&name) || name.is_empty() || name.starts_with('-') {
        return ("keep", "protected or checked out");
    }
    if merged || ahead == Some(0) {
        return ("delete", "fully merged");
    }
    if matches!(ahead, Some(1..=50)) {
        let lines = cherry.unwrap_or_default().trim();
        if !lines.is_empty() && lines.lines().all(|s| s.starts_with("- ") && s.len() > 2) {
            return ("delete", "all commits patch-equivalent upstream");
        }
    }
    ("keep", "unique commits or unverified history")
}

pub fn audit_branches(
    host: &impl RetentionHost,
    root: &Path,
    base: &str,
) -> io::Result<Vec<Value>> {
    if base.is_empty() || base.starts_with('-') || base.contains("..") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let git = |args: &[&str]| host.git(root, args, &[], Duration::from_secs(30));
    let names = git(&["branch", "--format=%(refname:short)"])?;
    let wt = git(&["worktree", "list", "--porcelain"])?;
    let active: BTreeSet<_> = wt
        .lines()
        .filter_map(|s| s.strip_prefix("branch refs/heads/"))
        .collect();
    let merged = git(&["branch", "--merged", base, "--format=%(refname:short)"])?;
    let integrated: BTreeSet<_> = merged.lines().collect();
    let mut out = Vec::new();
    for name in names.lines().filter(|s| !s.is_empty()) {
        let live = active.contains(name);
        let done = integrated.contains(name);
        let mut ahead = None;
        let mut cherry = None;
        if !live && !done && !name.starts_with('-') && !PROTECTED_BRANCHES.contains(&name) {
            ahead = git(&[
                "rev-list",
                "--count",
                &format!("{base}..refs/heads/{name}"),
                "--",
            ])
            .ok()
            .and_then(|s| s.trim().parse().ok());
            if matches!(ahead, Some(1..=50)) {
                cherry = git(&["cherry", base, &format!("refs/heads/{name}")]).ok();
            }
        }
        let (verdict, reason) = classify_branch(name, live, done, ahead, cherry.as_deref());
        out.push(json!({"branch":name,"verdict":verdict,"reason":reason}));
    }
    Ok(out)
}

pub fn worktrees_summary(
    root: &Path,
    trees: &[Tree],
    threshold: Option<usize>,
) -> (usize, Option<u64>) {
    let mut it = trees.iter().filter(|t| managed_path(root, &t.path));
    let count = it.clone().count();
    let total = if threshold.is_some_and(|max| count >= max) {
        None
    } else {
        it.try_fold(0u64, |s, t| s.checked_add(t.size_mb?))
    };
    (count, total)
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct TreeRecord {
        name: String,
        path: String,
        branch: String,
        age_days: f64,
        size_mb: Option<i64>,
        verdict: String,
        reason: String,
        untracked: Vec<String> => [],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct BranchRecord {
        name: String,
        verdict: String,
        reason: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ExternalTreeRecord {
        path: String,
        branch: String,
        locked: bool,
        missing: bool,
    }
}

pub fn matches_protected_branches(value: &str) -> bool {
    matches!(value, "main" | "master" | "develop" | "dev" | "trunk")
}

crate::native::patterns::compiled!(KANBAN_PATTERN, r#"^t_[0-9a-f]+$"#);

pub const MAX_CHERRY_AHEAD: usize = 50;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        branch => "",
        head,
        locked,
        path,
    }
}

crate::native::inputs::required! {
    Current {
        head,
    }
}

crate::native::inputs::assign! {
    Current {
        set_branch ["branch"],
        set_head ["head"],
        set_locked ["locked"] => true,
        set_path ["path"],
    }
}

crate::native::inputs::checks! {
    Current {
        has_locked ["locked"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protect_live_and_unverified_branches() {
        assert_eq!(classify_branch("main", false, true, None, None).0, "keep");
        assert_eq!(classify_branch("topic", true, true, None, None).0, "keep");
        assert_eq!(
            classify_branch("topic", false, false, Some(50), Some("- abc")).0,
            "delete"
        );
        assert_eq!(
            classify_branch("topic", false, false, Some(51), Some("- abc")).0,
            "keep"
        );
        assert_eq!(
            classify_branch("topic", false, false, Some(1), Some("")).0,
            "keep"
        );
    }
}
