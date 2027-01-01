//! Age, activity and disk-budget planning. Only an approved host can apply a decision.
use super::{
    worktree_archive::{archive_preflight, verify_archive, Archive},
    worktree_ops::{kanban, prune_tier_hours, Tree},
    worktree_retention::RetentionHost,
};
use serde_json::{json, Value};
use std::{io, path::Path};

#[derive(Clone, Debug)]
pub struct Settings {
    pub archive_dirty: bool,
    pub archive_max_file_mb: f64,
    pub archive_retention_days: f64,
    pub max_total_gb: f64,
}

pub fn sweep_settings(config: &Value) -> Settings {
    let c = &config["worktrees"];
    let number = |key: &str, default: f64| {
        c[key]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .unwrap_or(default)
    };
    Settings {
        archive_dirty: c["archive_dirty"].as_bool().unwrap_or(true),
        archive_max_file_mb: number("archive_max_file_mb", 50.0),
        archive_retention_days: number("archive_retention_days", 30.0),
        max_total_gb: number("max_total_gb", 0.0),
    }
}

pub fn classic_mode(s: &Settings) -> bool {
    !s.archive_dirty && s.max_total_gb == 0.0
}

#[derive(Clone, Debug)]
pub struct Decision {
    pub tree: Tree,
    pub action: &'static str,
    pub reason: String,
    pub age_hours: f64,
}

impl Decision {
    pub fn as_dict(&self) -> Value {
        json!({"name":self.tree.name(),"path":self.tree.path,"action":self.action,
            "reason":self.reason,"age_hours":self.age_hours,"size_mb":self.tree.size_mb})
    }

    pub fn destructive(&self) -> bool {
        matches!(
            self.action,
            "remove" | "remove-keep-branch" | "archive-remove"
        )
    }
}

pub fn plan_sweep(
    root: &Path,
    trees: &[Tree],
    settings: &Settings,
    now: f64,
    hours: f64,
    older_than_days: Option<f64>,
) -> Vec<Decision> {
    let mut plan = Vec::new();
    for tree in trees {
        let age = (now - tree.mtime.max(tree.activity)) / 3600.0;
        let dirty = tree.tracked_dirty || !tree.untracked.is_empty();
        let unpushed = !tree.merged && !tree.pushed_exact;
        let (action, reason) = if kanban(tree.name()) {
            ("skip-kanban", "owned by kanban gc")
        } else if tree.pinned {
            ("skip-resumable", "resumable session")
        } else if !tree.live_pids.is_empty() {
            ("skip-live-process", "in use")
        } else if tree.locked {
            ("skip-live-lock", "locked")
        } else if let Some(reason) = tree.protected(root) {
            ("keep", reason)
        } else if !age.is_finite()
            || !hours.is_finite()
            || hours < 0.0
            || age < prune_tier_hours(tree.name(), hours)
        {
            ("skip-young", "younger than its age tier")
        } else if dirty || unpushed {
            let why = if dirty {
                "uncommitted changes"
            } else {
                "unpushed commits"
            };
            if settings.archive_max_file_mb > 0.0
                && tree
                    .untracked
                    .iter()
                    .any(|(_, n)| (*n as f64) > settings.archive_max_file_mb * 1048576.0)
            {
                ("keep-large-untracked", "file exceeds archive cap")
            } else if settings.archive_dirty {
                ("archive-remove", why)
            } else if dirty {
                ("keep-dirty", why)
            } else {
                ("keep-unpushed", why)
            }
        } else if !tree.merged {
            ("remove-keep-branch", "pushed to origin; branch kept")
        } else {
            ("remove", "clean and merged")
        };
        plan.push(Decision {
            tree: tree.clone(),
            action,
            reason: reason.into(),
            age_hours: age,
        });
    }
    plan.sort_by(|a, b| a.tree.path.cmp(&b.tree.path));
    if settings.max_total_gb.is_finite() && settings.max_total_gb > 0.0 {
        let mut idle: Vec<_> = plan
            .iter_mut()
            .filter(|d| {
                matches!(d.action, "keep-dirty" | "keep-unpushed") && d.tree.size_mb.is_some()
            })
            .collect();
        idle.sort_by(|a, b| a.tree.mtime.total_cmp(&b.tree.mtime));
        let mut total: f64 = idle
            .iter()
            .map(|d| d.tree.size_mb.unwrap_or(0) as f64)
            .sum();
        for d in idle {
            if total <= settings.max_total_gb * 1024.0 {
                break;
            }
            d.action = "archive-remove";
            d.reason.push_str("; over worktrees.max_total_gb");
            total -= d.tree.size_mb.unwrap_or(0) as f64;
        }
    }
    if let Some(days) = older_than_days {
        for d in &mut plan {
            if d.destructive() && (!days.is_finite() || days < 0.0 || d.age_hours < days * 24.0) {
                d.action = "skip-young";
                d.reason = "below --older-than threshold".into();
            }
        }
    }
    plan
}

pub trait SweepHost: RetentionHost {
    /// Must resolve the actual local checkout, reject symlinks, and refresh all safety facts.
    fn inspect(&self, root: &Path, path: &Path) -> io::Result<Tree>;
    fn approve(&self, root: &Path, decision: &Decision) -> bool;
    /// Use a temporary index and verify the saved content and index against the approved tree.
    fn snapshot_verified(&self, root: &Path, tree: &Tree) -> io::Result<Archive>;
    /// Under the repository lock compare the full snapshot, authorization and archive ref.
    /// Refuse changed files, a new owner, an open PR branch or an unverified archive.
    fn remove_if_unchanged(
        &self,
        root: &Path,
        tree: &Tree,
        saved: Option<&Archive>,
        keep_branch: bool,
    ) -> io::Result<()>;
}

pub fn execute_plan(
    host: &impl SweepHost,
    root: &Path,
    d: &Decision,
    settings: &Settings,
) -> io::Result<Option<Archive>> {
    let tree = &d.tree;
    let must_save =
        tree.tracked_dirty || !tree.untracked.is_empty() || (!tree.merged && !tree.pushed_exact);
    if !d.destructive()
        || tree.protected(root).is_some()
        || (must_save && d.action != "archive-remove")
        || !d.age_hours.is_finite()
        || d.age_hours < 0.0
        || !host.approve(root, d)
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let check = || -> io::Result<()> {
        if host.inspect(root, &tree.path)? != *tree {
            return Err(io::Error::other("worktree changed"));
        }
        archive_preflight(host, root, tree, settings.archive_max_file_mb)
    };
    check()?;
    let saved = if d.action == "archive-remove" {
        let archive = host.snapshot_verified(root, tree)?;
        if !verify_archive(tree, &archive) {
            return Err(io::Error::other("archive mismatch"));
        }
        Some(archive)
    } else {
        None
    };
    check()?;
    host.remove_if_unchanged(
        root,
        tree,
        saved.as_ref(),
        !tree.merged || d.action != "remove",
    )?;
    Ok(saved)
}

pub fn lookup_archive_reasons(key: &str) -> Option<&'static str> {
    match key {
        "dirty" => Some("uncommitted changes"),
        "unpushed" => Some("unpushed commits"),
        _ => None,
    }
}

pub fn matches_protected_branches(value: &str) -> bool {
    matches!(value, "main" | "master" | "develop" | "dev" | "trunk")
}

crate::native::inputs::required! {
    Memo {
        heads,
    }
    Settings {
        archive_dirty,
        archive_max_file_mb,
        archive_retention_days,
        max_total_gb,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Memo {
        heads ["heads"],
    }
}

crate::native::inputs::assign! {
    Memo {
        set_heads ["heads"],
    }
    Settings {
        set_archive_dirty ["archive_dirty"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_and_size_limits_win_over_pressure() {
        let root = std::env::temp_dir();
        let mut t = Tree {
            path: root.join(".worktrees/amateras-1"),
            branch: "feature".into(),
            head: "abc".into(),
            staged: "index".into(),
            fingerprint: "bytes".into(),
            mtime: 0.,
            activity: 0.,
            size_mb: Some(2048),
            tracked_dirty: true,
            untracked: vec![],
            merged: false,
            pushed_exact: false,
            live_pids: Default::default(),
            locked: false,
            pinned: false,
            complete: true,
            blocker: None,
        };
        let s = sweep_settings(&json!({"worktrees":{"archive_dirty":false,"max_total_gb":1}}));
        let action =
            |t: &Tree| plan_sweep(&root, std::slice::from_ref(t), &s, 100000., 24., None)[0].action;
        assert_eq!(action(&t), "archive-remove");
        t.activity = 99990.;
        assert_eq!(action(&t), "skip-young");
        t.activity = 0.;
        t.untracked.push(("large".into(), 51 * 1048576));
        assert_eq!(action(&t), "keep-large-untracked");
        t.live_pids.insert(1);
        assert_eq!(action(&t), "skip-live-process");
    }
}
