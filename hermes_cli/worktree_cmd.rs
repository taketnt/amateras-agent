//! Worktree CLI over an explicitly supplied local repository.
use super::{
    worktree_archive::{find_archive, list_archives, restore_plan, Archive, Restore},
    worktree_gc::{audit_branches, audit_external_trees, audit_worktrees},
    worktree_ops::{managed_path, Tree},
    worktree_sweep::{execute_plan, plan_sweep, sweep_settings, SweepHost},
};
use serde_json::{json, Value};
use std::{io, path::Path};

pub fn fmt_size(size: Option<u64>) -> String {
    match size {
        None => "?".into(),
        Some(n) if n >= 1024 => format!("{:.1}G", n as f64 / 1024.0),
        Some(n) => format!("{n}M"),
    }
}

pub trait CommandHost: SweepHost {
    fn inventory(&self, root: &Path) -> io::Result<Vec<Tree>>;
    fn branch_tip(&self, root: &Path, branch: &str) -> io::Result<(Option<String>, bool)>;
    fn approve_restore(&self, root: &Path, archive: &Archive, path: &Path, mode: &Restore) -> bool;
    /// Recheck ref, checkout status and branch tip under lock. Never overwrite a destination.
    fn restore_if_unchanged(
        &self,
        root: &Path,
        archive: &Archive,
        path: &Path,
        mode: &Restore,
    ) -> io::Result<()>;
    /// Require a separate approval for the exact local branch and tip. Re-audit before deleting.
    fn delete_approved_branch(&self, root: &Path, base: &str, branch: &str) -> io::Result<()> {
        let _ = (root, base, branch);
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

pub fn cmd_worktree(
    host: &impl CommandHost,
    root: &Path,
    base: &str,
    args: &Value,
    config: &Value,
    now: f64,
) -> io::Result<String> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    if !root.is_absolute() || !now.is_finite() || !args.is_object() {
        return Err(invalid());
    }
    let older = if args["older_than"].is_null() {
        None
    } else {
        Some(
            args["older_than"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.)
                .ok_or_else(invalid)?,
        )
    };
    let as_json = args["json"] == true;
    let dry = args["dry_run"] != false;
    if args["emergency"] == true {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "emergency cleanup requires separate repository approvals",
        ));
    }
    let mut lines = Vec::new();
    let result = match args["worktree_action"].as_str().unwrap_or("list") {
        "list" => {
            let trees = host.inventory(root)?;
            let records = audit_worktrees(root, &trees, now, older);
            let external = audit_external_trees(root, &trees);
            let branches = audit_branches(host, root, base)?;
            let archives: Vec<_> = list_archives(host,root)?.into_iter().map(|a|
                json!({"name":a.name,"ref":a.reference,"sha":a.sha,"created":a.created,"meta":a.meta})).collect();
            for a in &archives {
                lines.push(format!("archive {}", a["name"]));
            }
            for r in &records {
                lines.push(format!(
                    "{}  {}  {}  {}",
                    fmt_size(r["size_mb"].as_u64()),
                    r["name"],
                    r["verdict"],
                    r["reason"]
                ));
            }
            for r in &external {
                lines.push(format!("external {}", r["path"]));
            }
            for b in &branches {
                lines.push(format!("{} {} {}", b["branch"], b["verdict"], b["reason"]));
            }
            if lines.is_empty() {
                lines.push("No worktrees under .worktrees/".into());
            }
            json!({"repo":root,"trees":records,"external_trees":external,"branches":branches,"archives":archives})
        }
        "prune" => {
            if args["trees_only"] == true && args["branches_only"] == true {
                return Err(invalid());
            }
            let s = sweep_settings(config);
            let mut actions = Vec::new();
            let mut kept = Vec::new();
            let mut sweep = Vec::new();
            if args["branches_only"] != true {
                for d in plan_sweep(root, &host.inventory(root)?, &s, now, 24., older) {
                    let line = format!("{} {} ({})", d.action, d.tree.name(), d.reason);
                    sweep.push(d.as_dict());
                    if d.destructive() {
                        if !dry {
                            if let Some(a) = execute_plan(host, root, &d, &s)? {
                                actions.push(format!("saved {}", a.reference));
                            }
                        }
                        actions.push(line.clone());
                    } else {
                        kept.push(d.as_dict());
                    }
                    lines.push(line);
                }
            }
            if args["trees_only"] != true {
                for b in audit_branches(host, root, base)? {
                    if b["verdict"] != "delete" {
                        continue;
                    }
                    let name = b["branch"].as_str().ok_or_else(invalid)?;
                    if !dry {
                        host.delete_approved_branch(root, base, name)?;
                    }
                    actions.push(format!("delete branch {name}"));
                    lines.push(format!("delete branch {name}"));
                }
            }
            lines.insert(
                0,
                format!(
                    "{} action(s) {}",
                    actions.len(),
                    if dry { "planned" } else { "done" }
                ),
            );
            json!({"repo":root,"dry_run":dry,"actions":actions,"preserved":kept,"sweep":sweep})
        }
        "restore" => {
            let name = args["name"]
                .as_str()
                .filter(|n| !n.is_empty())
                .ok_or_else(invalid)?;
            let archives = list_archives(host, root)?;
            let a = find_archive(&archives, name).ok_or(io::ErrorKind::NotFound)?;
            let dest = Path::new(a.meta["path"].as_str().ok_or_else(invalid)?);
            if !managed_path(root, dest) {
                return Err(invalid());
            }
            let branch = a.meta["branch"].as_str().unwrap_or_default();
            let (tip, checked) = if branch.is_empty() {
                (None, false)
            } else {
                if branch.starts_with('-') || !super::worktree_ops::safe_relative(Path::new(branch))
                {
                    return Err(invalid());
                }
                host.branch_tip(root, branch)?
            };
            let mode = restore_plan(a, dest, None, tip.as_deref(), checked)?;
            if !dry {
                if !host.approve_restore(root, a, dest, &mode) {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                host.restore_if_unchanged(root, a, dest, &mode)?;
            }
            lines.push(format!(
                "{} {} ({mode:?})",
                if dry { "Would restore" } else { "Restored" },
                dest.display()
            ));
            json!({"repo":root,"path":dest,"dry_run":dry,"ref":a.reference,"detached":mode == Restore::Detached})
        }
        _ => return Err(invalid()),
    };
    if as_json {
        serde_json::to_string_pretty(&result).map_err(io::Error::other)
    } else {
        Ok(lines.join("\n"))
    }
}

crate::native::inputs::required! {
    Item {
        bytes,
        path,
    }
    Result {
        branch,
        detached,
        head,
        path,
        ref_field ["ref"],
        skipped_untracked,
    }
    Settings {
        archive_retention_days,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_boundary() {
        assert_eq!(fmt_size(None), "?");
        assert_eq!(fmt_size(Some(1023)), "1023M");
        assert_eq!(fmt_size(Some(1536)), "1.5G");
    }
}
