//! Archive identity, preflight, and restore decisions for authorized local Git hosts.
use super::{
    worktree_ops::{safe_relative, Tree},
    worktree_retention::{removal_blocker, RetentionHost},
};
use serde_json::{json, Value};
use std::{io, path::Path, time::Duration};

pub const ARCHIVE_PREFIX: &str = "refs/amateras/archive/";

#[derive(Clone, Debug, PartialEq)]
pub struct Archive {
    pub reference: String,
    pub name: String,
    pub sha: String,
    pub created: f64,
    pub meta: Value,
    pub staged: String,
}

pub fn ref_safe(name: &str) -> String {
    let mut out = String::new();
    let mut invalid = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || "._-".contains(c) {
            invalid = false;
            out.push(c);
        } else if !invalid {
            invalid = true;
            out.push('-');
        }
    }
    let base = out.trim_matches(['-', '.']).replace("..", "-");
    let name = base.strip_suffix(".lock").unwrap_or(&base);
    if name.is_empty() {
        "tree".into()
    } else {
        name.into()
    }
}

pub fn archive_preflight(
    host: &impl RetentionHost,
    root: &Path,
    tree: &Tree,
    max_mb: f64,
) -> io::Result<()> {
    if let Some(reason) = tree.protected(root) {
        return Err(io::Error::other(reason.to_owned()));
    }
    if !max_mb.is_finite() || max_mb < 0.0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut skipped = Vec::new();
    for (path, size) in &tree.untracked {
        if !safe_relative(path) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if max_mb > 0.0 && (*size as f64) > max_mb * 1048576.0 {
            skipped.push(json!({"path":path,"bytes":size}));
        }
    }
    if let Some((_, reason)) = removal_blocker(host, &tree.path, &skipped, true) {
        return Err(io::Error::other(reason));
    }
    Ok(())
}

pub fn list_archives(host: &impl RetentionHost, root: &Path) -> io::Result<Vec<Archive>> {
    let output = host.git(
        root,
        &[
            "for-each-ref",
            "--sort=-creatordate",
            "--format=%(refname)%00%(objectname)%00%(creatordate:unix)%00%(contents:body)%00",
            ARCHIVE_PREFIX,
        ],
        &[],
        Duration::from_secs(60),
    )?;
    let mut out = Vec::new();
    let fields: Vec<_> = output.split('\0').collect();
    for row in fields.chunks_exact(4) {
        let reference = row[0].trim();
        let Some(name) = reference.strip_prefix(ARCHIVE_PREFIX) else {
            continue;
        };
        let meta = row[3]
            .find('{')
            .and_then(|i| serde_json::from_str(&row[3][i..]).ok())
            .unwrap_or_else(|| json!({}));
        out.push(Archive {
            reference: reference.into(),
            name: name.into(),
            sha: row[1].into(),
            created: row[2].parse().unwrap_or_default(),
            meta,
            staged: String::new(),
        });
    }
    Ok(out)
}

pub fn find_archive<'a>(entries: &'a [Archive], name: &str) -> Option<&'a Archive> {
    let id = name.strip_prefix(ARCHIVE_PREFIX).unwrap_or(name);
    entries.iter().find(|a| a.name == id).or_else(|| {
        entries
            .iter()
            .find(|a| a.meta["name"] == name || a.name == ref_safe(name))
    })
}

pub fn expired_archives(entries: &[Archive], days: f64, now: f64) -> Vec<&Archive> {
    entries
        .iter()
        .filter(|a| {
            days.is_finite()
                && days > 0.0
                && now.is_finite()
                && a.created > 0.0
                && a.created < now - days * 86400.0
                && a.reference.starts_with(ARCHIVE_PREFIX)
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Restore {
    CreateBranch,
    ReuseBranch,
    Detached,
}

pub fn restore_plan(
    archive: &Archive,
    destination: &Path,
    required: Option<(&str, &str, &str)>,
    tip: Option<&str>,
    checked_out: bool,
) -> io::Result<Restore> {
    let branch = archive.meta["branch"].as_str().unwrap_or_default();
    if !destination.is_absolute()
        || archive.sha.is_empty()
        || !archive.reference.starts_with(ARCHIVE_PREFIX)
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if let Some((reference, sha, name)) = required {
        if reference != archive.reference
            || sha != archive.sha
            || branch.is_empty()
            || branch != name
            || archive.meta["path"] != json!(destination)
        {
            return Err(io::Error::other("archive identity mismatch"));
        }
    }
    Ok(
        if branch.is_empty() || branch.starts_with('-') || !safe_relative(Path::new(branch)) {
            Restore::Detached
        } else if tip.is_none() {
            Restore::CreateBranch
        } else if !checked_out && archive.meta["head"].as_str() == tip {
            Restore::ReuseBranch
        } else {
            Restore::Detached
        },
    )
}

/// A confirmed snapshot must cover both the worktree and exact staged index.
pub fn verify_archive(tree: &Tree, archive: &Archive) -> bool {
    archive.reference.starts_with(ARCHIVE_PREFIX)
        && !archive.sha.is_empty()
        && archive.staged == tree.staged
        && archive.meta["path"] == json!(tree.path)
        && archive.meta["head"] == tree.head
        && archive.meta["branch"] == tree.branch
        && archive.meta["index_commit"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        && archive.meta["skipped_untracked"]
            .as_array()
            .is_some_and(Vec::is_empty)
}

crate::native::failure::named! {
    ArchiveError: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        branch,
        created,
        head,
        index_commit,
        path,
        skipped_untracked || [],
    }
}

crate::native::inputs::required! {
    Meta {
        branch,
        created,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_references_and_safe_restore() {
        assert_eq!(ref_safe("../feature/a.lock"), "feature-a");
        let path = std::env::temp_dir().join("example-tree");
        let a = Archive {
            reference: format!("{ARCHIVE_PREFIX}demo"),
            name: "demo".into(),
            sha: "sha".into(),
            created: 1.0,
            meta: json!({"head":"old","branch":"topic","path":path}),
            staged: String::new(),
        };
        assert_eq!(
            restore_plan(&a, &path, None, Some("new"), false).unwrap(),
            Restore::Detached
        );
        assert!(restore_plan(
            &a,
            &path,
            Some((&a.reference, "wrong", "topic")),
            None,
            false
        )
        .is_err());
    }
}
