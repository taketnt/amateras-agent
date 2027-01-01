//! Split tracked changes and colliding untracked paths before an authorized local update.
use super::update_cmd_git::is_object_id;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LocalChanges {
    pub tracked: bool,
    pub conflicted: bool,
    pub intent_to_add: Vec<String>,
    pub stash_untracked: Vec<String>,
    pub leave_untracked: Vec<String>,
    pub records: Vec<String>,
}

impl LocalChanges {
    pub fn needs_moving(&self) -> bool {
        self.tracked || !self.stash_untracked.is_empty()
    }
}

fn local_path(path: &str) -> bool {
    let name = path.strip_suffix('/').unwrap_or(path);
    !name.contains(['\0', '\\'])
        && name.as_bytes().get(1).is_none_or(|c| *c != b':')
        && name
            .split('/')
            .all(|s| !matches!(s, "" | "." | "..") && !s.eq_ignore_ascii_case(".git"))
}

pub fn porcelain_records(text: &str) -> Result<Vec<&str>, &'static str> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut fields = text
        .strip_suffix('\0')
        .ok_or("incomplete Git status")?
        .split('\0');
    let mut records = Vec::new();
    while let Some(row) = fields.next() {
        let code = row.get(..2).ok_or("missing status code")?;
        if row.as_bytes().get(2) != Some(&b' ')
            || !local_path(&row[3..])
            || !code.bytes().all(|b| b" MADRCTU?!".contains(&b))
        {
            return Err("invalid Git status");
        }
        if code.contains(['R', 'C']) && !fields.next().is_some_and(local_path) {
            return Err("incomplete rename");
        }
        records.push(row);
    }
    Ok(records)
}

#[derive(Default)]
pub struct TargetTree {
    files: BTreeSet<String>,
    dirs: BTreeSet<String>,
}

impl TargetTree {
    pub fn extend(&mut self, paths: &[String]) -> Result<(), &'static str> {
        for path in paths {
            if !local_path(path) {
                return Err("invalid tree path");
            }
            let path = path.trim_end_matches('/').to_lowercase();
            for (pos, _) in path.match_indices('/') {
                self.dirs.insert(path[..pos].into());
            }
            self.files.insert(path);
        }
        Ok(())
    }

    pub fn untracked_collides(&self, path: &str) -> bool {
        let path = path.trim_end_matches('/').to_lowercase();
        self.files.contains(&path)
            || self.dirs.contains(&path)
            || path
                .match_indices('/')
                .any(|(i, _)| self.files.contains(&path[..i]))
    }
}

pub fn scan_local_changes(
    porcelain: &str,
    target: Option<&TargetTree>,
) -> Result<LocalChanges, &'static str> {
    let mut out = LocalChanges::default();
    for record in porcelain_records(porcelain)? {
        let code = &record[..2];
        let path = &record[3..];
        if code == "!!" {
            continue;
        }
        out.records.push(record.to_string());
        if code == "??" {
            if target.is_none_or(|tree| tree.untracked_collides(path)) {
                out.stash_untracked.push(path.to_owned());
            } else {
                out.leave_untracked.push(path.to_owned());
            }
        } else {
            out.tracked = true;
            out.conflicted |= code.contains('U') || matches!(code, "AA" | "DD");
            if code == " A" {
                out.intent_to_add.push(path.to_owned());
            }
        }
    }
    Ok(out)
}

pub fn pathspec(paths: &[String]) -> Result<Vec<String>, &'static str> {
    if paths.is_empty() || paths.iter().any(|s| !local_path(s)) {
        return Err("invalid literal path list");
    }
    let mut out = vec!["--".to_string()];
    out.extend(
        paths
            .iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|path| format!(":(literal){path}")),
    );
    Ok(out)
}

pub fn resolve_stash_selector(list: &str, oid: &str) -> Option<usize> {
    if !is_object_id(oid) {
        return None;
    }
    let mut matches = list.lines().filter_map(|line| {
        let (selector, hash) = line.split_once(' ')?;
        if hash.trim() != oid {
            return None;
        }
        selector
            .strip_prefix("stash@{")?
            .strip_suffix('}')?
            .parse::<usize>()
            .ok()
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub fn stash_apply_failed_only_on_existing_untracked(stderr: &str) -> bool {
    let mut found = false;
    for line in stderr.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if line.contains("already exists, no checkout")
            || line.contains("could not restore untracked files from stash")
        {
            found = true;
        } else if !line.starts_with("warning:") && !line.starts_with("hint:") {
            return false;
        }
    }
    found
}

pub struct ApplyReport {
    pub success: bool,
    pub stderr: String,
    pub conflicts: bool,
    pub restored_bytes_verified: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Disposition {
    Parked,
    NeedsReview,
    RestoredRetained,
    Restored,
}

/// Scope an implementation to one checkout and hold the move gate across each verified action.
pub trait StashHost {
    fn approved(&self, action: &str, oid: &str, changes: Option<&LocalChanges>) -> bool;
    fn push_verified(&mut self, changes: &LocalChanges) -> Result<String, &'static str>;
    fn apply_if_clean(&mut self, oid: &str) -> Result<ApplyReport, &'static str>;
    fn stash_list(&self) -> Option<String>;
    fn drop_if_unchanged(&mut self, selector: usize, oid: &str) -> bool;
}

pub fn stash_local_changes_if_needed(
    host: &mut impl StashHost,
    changes: &LocalChanges,
) -> Result<Option<String>, &'static str> {
    if !changes.needs_moving() {
        return Ok(None);
    }
    if changes.conflicted {
        return Err("resolve existing conflicts first");
    }
    if !host.approved("stash", "", Some(changes)) {
        return Err("stash not approved");
    }
    let oid = host.push_verified(changes)?;
    if !is_object_id(&oid) {
        return Err("unverified stash identity");
    }
    Ok(Some(oid))
}

pub fn restore_stashed_changes(
    host: &mut impl StashHost,
    oid: &str,
) -> Result<Disposition, &'static str> {
    if !is_object_id(oid) {
        return Err("invalid stash identity");
    }
    if !host.approved("apply", oid, None) {
        return Ok(Disposition::Parked);
    }
    let report = host.apply_if_clean(oid)?;
    if report.conflicts
        || !report.restored_bytes_verified
        || (!report.success && !stash_apply_failed_only_on_existing_untracked(&report.stderr))
    {
        return Ok(Disposition::NeedsReview);
    }
    let selector = host
        .stash_list()
        .and_then(|s| resolve_stash_selector(&s, oid));
    if let Some(index) = selector {
        if host.approved("drop", oid, None) && host.drop_if_unchanged(index, oid) {
            return Ok(Disposition::Restored);
        }
    }
    Ok(Disposition::RestoredRetained)
}

pub fn matches_non_runtime_suffixes(value: &str) -> bool {
    matches!(
        value,
        ".md"
            | ".mdx"
            | ".rst"
            | ".txt"
            | ".adoc"
            | ".png"
            | ".jpg"
            | ".jpeg"
            | ".gif"
            | ".svg"
            | ".webp"
            | ".ico"
    )
}

pub const AUTOSTASH_WARN_AGE_DAYS: usize = 7;

crate::native::inputs::required! {
    Step {
        whole,
    }
}

crate::native::inputs::assign! {
    Step {
        set_whole ["whole"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collision_by_ancestor_or_directory_and_rename_source_skipped() {
        let mut tree = TargetTree::default();
        tree.extend(&["Src/new.rs".into(), "file".into()]).unwrap();
        let changes = scan_local_changes(
            "R  renamed\0old\0?? src/\0?? file/nested\0?? safe\0",
            Some(&tree),
        )
        .unwrap();
        assert!(changes.tracked);
        assert_eq!(changes.stash_untracked, ["src/", "file/nested"]);
        assert_eq!(changes.leave_untracked, ["safe"]);
        assert!(porcelain_records("R  incomplete\0").is_err());
    }

    #[test]
    fn do_not_drop_ambiguous_stashes() {
        let id = "a".repeat(40);
        assert_eq!(
            resolve_stash_selector(&format!("stash@{{2}} {id}"), &id),
            Some(2)
        );
        assert_eq!(
            resolve_stash_selector(&format!("stash@{{2}} {id}\nstash@{{3}} {id}"), &id),
            None
        );
        assert!(!stash_apply_failed_only_on_existing_untracked(
            "file already exists, no checkout\nfatal: failed"
        ));
        assert!(scan_local_changes("UU file\0", None).unwrap().conflicted);
    }
}
