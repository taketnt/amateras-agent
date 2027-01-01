//! Early local repair. The host must own the install and hold its recovery claim.
use super::update_cmd_git::is_object_id as git_id;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub const ZIP_SWAP_JOURNAL: &str = ".amateras-update-zip-swap";
pub const INTERRUPTED_PULL_MARKER: &str = "amateras-update-pull";
pub const RECOVERY_CLOSURE_DIR: &str = "amateras-update-recovery";
pub const MAX_ATTEMPTS: u64 = 3;

pub fn is_object_id(id: &str) -> bool {
    git_id(id) && !id.bytes().any(|c| c.is_ascii_uppercase())
}

pub fn read_marker_attempts(raw: &str) -> u64 {
    let raw = raw.trim_start_matches('\u{feff}').trim();
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) {
        return map.get("attempts").and_then(Value::as_u64).unwrap_or(0);
    }
    raw.lines()
        .rev()
        .filter_map(|s| s.split_once('='))
        .find(|(k, _)| k.trim() == "attempts")
        .and_then(|(_, v)| v.trim().parse().ok())
        .unwrap_or(0)
}

pub fn git_dir(root: &Path, gitfile: Option<&str>) -> Option<PathBuf> {
    if !root.is_absolute() {
        return None;
    }
    let Some(raw) = gitfile else {
        return Some(root.join(".git"));
    };
    let path = raw
        .trim_start_matches('\u{feff}')
        .trim()
        .strip_prefix("gitdir:")?
        .trim();
    (!path.is_empty() && !path.chars().any(char::is_control)).then(|| root.join(path))
}

pub fn recovery_closure_dir(git: &Path, pre: &str) -> Option<PathBuf> {
    is_object_id(pre).then(|| git.join(RECOVERY_CLOSURE_DIR).join(pre))
}

pub fn git_operation_in_progress(present: impl Fn(&str) -> bool) -> Option<&'static str> {
    for (path, action) in [
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
    ] {
        if present(path) {
            return Some(
                if path == "rebase-apply" && present("rebase-apply/applying") {
                    "am"
                } else {
                    action
                },
            );
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryDecision {
    Skip,
    Busy,
    RetryLimit,
    Repair,
}

pub fn recover_if_needed(
    explicit: bool,
    package_manager_command: bool,
    owned: bool,
    marker_contents: &[String],
    missing: bool,
    busy: bool,
) -> RecoveryDecision {
    if !owned
        || (!explicit && (package_manager_command || (marker_contents.is_empty() && !missing)))
    {
        return RecoveryDecision::Skip;
    }
    if busy {
        return RecoveryDecision::Busy;
    }
    if !explicit
        && marker_contents
            .iter()
            .any(|s| read_marker_attempts(s) >= MAX_ATTEMPTS)
    {
        return RecoveryDecision::RetryLimit;
    }
    RecoveryDecision::Repair
}

#[derive(Clone, Debug)]
pub struct Marker {
    pub pid: u32,
    pub pre: String,
    pub target: String,
    pub stash: Option<String>,
    pub rollback: Option<String>,
    pub named_ref: Option<String>,
    pub index_lock: Option<String>,
    pub foreign_lock: Option<String>,
}

impl Marker {
    pub fn parse(input: &str) -> Option<Self> {
        if input.len() > 65536 {
            return None;
        }
        let mut fields = BTreeMap::new();
        for line in input.trim_start_matches('\u{feff}').lines() {
            let (k, v) = line.split_once('=')?;
            if v.chars().any(char::is_control) || fields.insert(k.trim(), v.trim()).is_some() {
                return None;
            }
        }
        let field = |k: &str| fields.get(k).map(|v| v.to_string());
        let pid = field("pid")?.parse::<u32>().ok()?;
        let pre = field("pre")?;
        let target = field("target")?;
        let stash = field("stash").filter(|s| !s.is_empty());
        if pid == 0
            || !is_object_id(&pre)
            || !is_object_id(&target)
            || stash.as_ref().is_some_and(|s| !is_object_id(s))
        {
            return None;
        }
        let rollback = field("rollback").filter(|s| !s.is_empty());
        let named_ref = field("ref");
        if let Some(mode) = rollback.as_deref() {
            let name = named_ref.as_deref()?;
            if !matches!(mode, "branch" | "detach")
                || (name.is_empty() && mode == "branch")
                || (!name.is_empty()
                    && (!name.starts_with("refs/heads/")
                        || name.contains("..")
                        || name.contains([' ', '\\', ':', '~', '^', '?', '*', '['])
                        || name.ends_with('/')))
            {
                return None;
            }
        }
        Some(Self {
            pid,
            pre,
            target,
            stash,
            rollback,
            named_ref,
            index_lock: field("index_lock"),
            foreign_lock: field("foreign_lock"),
        })
    }

    pub fn lock_predates_move(&self, identity: &str) -> bool {
        self.index_lock
            .as_ref()
            .is_none_or(|s| !s.is_empty() && s == identity)
            || (!identity.is_empty() && self.foreign_lock.as_deref() == Some(identity))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blob {
    pub id: String,
    pub mode: u32,
}
impl Blob {
    fn valid(&self) -> bool {
        is_object_id(&self.id) && matches!(self.mode, 0o100644 | 0o100755 | 0o120000)
    }
}

pub struct PathEvidence {
    pub relative: String,
    pub original: Option<Blob>,
    pub candidates: Vec<Option<Blob>>,
    pub current: Option<Blob>,
    /// A regular-file prefix verified against the actual target blob in this checkout.
    pub verified_partial: bool,
}

#[derive(Default, Debug)]
pub struct RestorePlan {
    pub restore: Vec<String>,
    pub remove_added: Vec<String>,
    pub keep_aside: Vec<String>,
    pub untouched: Vec<String>,
}

pub fn paths_git_wrote(evidence: &[PathEvidence]) -> Result<RestorePlan, &'static str> {
    let mut plan = RestorePlan::default();
    let mut seen = BTreeSet::new();
    for e in evidence {
        let path = &e.relative;
        if path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .any(|s| matches!(s, "" | "." | "..") || s.eq_ignore_ascii_case(".git"))
            || !seen.insert(path.to_lowercase())
            || e.candidates.is_empty()
            || e.original
                .iter()
                .chain(e.current.iter())
                .chain(e.candidates.iter().flatten())
                .any(|b| !b.valid())
        {
            return Err("unverified worktree evidence");
        }
        if e.current == e.original {
            continue;
        }
        let complete = e.candidates.contains(&e.current);
        let partial = !complete
            && e.verified_partial
            && e.current.as_ref().is_some_and(|b| b.mode != 0o120000)
            && e.candidates.iter().flatten().any(|b| b.mode != 0o120000);
        if !complete && !partial && e.current.is_some() {
            plan.untouched.push(path.clone());
            continue;
        }
        if partial {
            plan.keep_aside.push(path.clone());
        }
        if e.original.is_some() {
            plan.restore.push(path.clone());
        } else {
            plan.remove_added.push(path.clone());
        }
    }
    Ok(plan)
}

/// All reads and writes operate on the claimed root. Do not execute paths supplied by a marker.
pub trait RecoveryHost {
    fn exclusive(&self) -> bool;
    fn marker(&self) -> Result<Option<String>, String>;
    fn owner_dead(&self, pid: u32) -> bool;
    fn current(&self) -> Result<(String, String), String>;
    fn git_idle(&self) -> bool;
    fn index_lock(&self) -> Result<Option<String>, String>;
    fn approve(&self, action: &str, marker: &Marker) -> bool;
    fn release_dead_lock_if_unchanged(&mut self, identity: &str) -> bool;
    fn rollback_if_unchanged(&mut self, marker: &Marker) -> bool;
    fn evidence(&self, marker: &Marker) -> Result<Vec<PathEvidence>, String>;
    /// Verify evidence and bounds again, preserve partial writes before restoring.
    fn restore_owned(&mut self, marker: &Marker, plan: &RestorePlan) -> bool;
    fn verified(&self, marker: &Marker, plan: &RestorePlan) -> bool;
    fn retire_if_unchanged(&mut self, raw: &str) -> bool;
}

pub fn restore_interrupted_pull(host: &mut impl RecoveryHost) -> Result<bool, String> {
    if !host.exclusive() {
        return Err("recovery lock unavailable".into());
    }
    let Some(raw) = host.marker()? else {
        return Ok(false);
    };
    let marker = Marker::parse(&raw).ok_or("unrecognized update marker")?;
    if !host.owner_dead(marker.pid) || !host.git_idle() {
        return Err("checkout busy".into());
    }
    let (head, branch) = host.current()?;
    if head != marker.pre && head != marker.target {
        return Err("checkout moved independently".into());
    }
    if let Some(id) = host.index_lock()? {
        if id.is_empty()
            || marker.lock_predates_move(&id)
            || !host.approve("release-dead-lock", &marker)
            || !host.release_dead_lock_if_unchanged(&id)
        {
            return Err("index locked".into());
        }
    }
    let mut changed = false;
    if head == marker.target && head != marker.pre {
        if marker.rollback.is_none() {
            if !host.approve("retire-marker", &marker) || !host.retire_if_unchanged(&raw) {
                return Err("completed move still recorded".into());
            }
            return Ok(false);
        }
        if marker.named_ref.as_deref() != Some(branch.as_str())
            || !host.approve("rollback", &marker)
            || !host.rollback_if_unchanged(&marker)
            || host.current()?.0 != marker.pre
        {
            return Err("rollback unverified".into());
        }
        changed = true;
    }
    let plan = paths_git_wrote(&host.evidence(&marker)?)?;
    if !plan.restore.is_empty() || !plan.remove_added.is_empty() {
        if !host.exclusive()
            || !host.git_idle()
            || !host.approve("restore", &marker)
            || !host.restore_owned(&marker, &plan)
        {
            return Err("checkout recovery pending".into());
        }
        changed = true;
    }
    if !host.verified(&marker, &plan)
        || !host.approve("retire-marker", &marker)
        || !host.retire_if_unchanged(&raw)
    {
        return Err("recovery verification pending".into());
    }
    Ok(changed)
}

pub fn matches_git_value_options(value: &str) -> bool {
    matches!(
        value,
        "-C" | "-c"
            | "--git-dir"
            | "--work-tree"
            | "--namespace"
            | "--config-env"
            | "--super-prefix"
            | "--attr-source"
    )
}

pub fn matches_reader_git(value: &str) -> bool {
    matches!(
        value,
        "annotate"
            | "blame"
            | "cat-file"
            | "check-attr"
            | "check-ignore"
            | "check-mailmap"
            | "check-ref-format"
            | "cherry"
            | "count-objects"
            | "describe"
            | "diff"
            | "diff-files"
            | "diff-index"
            | "diff-tree"
            | "for-each-ref"
            | "fsmonitor--daemon"
            | "grep"
            | "help"
            | "log"
            | "ls-files"
            | "ls-remote"
            | "ls-tree"
            | "merge-base"
            | "name-rev"
            | "range-diff"
            | "rev-list"
            | "rev-parse"
            | "shortlog"
            | "show"
            | "show-branch"
            | "show-ref"
            | "status"
            | "var"
            | "verify-commit"
            | "verify-tag"
            | "version"
            | "whatchanged"
            | "credential"
            | "credential-cache"
            | "credential-store"
            | "fetch"
            | "fetch-pack"
            | "http-fetch"
            | "index-pack"
            | "pack-objects"
            | "remote-http"
            | "remote-https"
            | "upload-pack"
    )
}

pub fn matches_never_locks(value: &str) -> bool {
    matches!(value, "credential-cache--daemon" | "fsmonitor--daemon")
}

pub const ORDERED_GIT_LOCATION_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
];

crate::native::patterns::compiled!(OID_PATTERN, r#"\A(?:[0-9a-f]{40}(?:[0-9a-f]{24})?)\z"#);

pub const INTERRUPTED_PULL_MAX_AGE_SECONDS: usize = 10 * 60;
pub const RESTORE_CLAIM_WAIT_SECONDS: f64 = 10.0;
pub const EARLY_CORE_INSTALL_MAX_ATTEMPTS: usize = 3;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        foreign_lock => "",
        git => "",
        pid => "",
        pre => "",
        ref_field ["ref"] => "",
        rollback => "",
        stash => "",
        target => "",
    }
}

crate::native::inputs::required! {
    Fields {
        foreign_lock,
        index_lock,
        ref_field ["ref"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Fields {
        index_lock ["index_lock"],
        ref_field ["ref"],
    }
}

crate::native::inputs::normalized! {
    Fields {
        foreign_lock_strip ["foreign_lock"] trim false false => "",
        git_strip ["git"] trim false false => "",
        pre_strip ["pre"] trim false false => "",
        ref_field_strip ["ref"] trim false false => "",
        rollback_strip ["rollback"] trim false false => "",
        stash_strip ["stash"] trim false false => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_and_managed_git_operations() {
        assert_eq!(read_marker_attempts("attempts=1\nattempts=3"), 3);
        assert_eq!(read_marker_attempts(r#"{"attempts":true}"#), 0);
        assert_eq!(
            recover_if_needed(false, false, true, &["attempts=3".into()], false, false),
            RecoveryDecision::RetryLimit
        );
        assert_eq!(
            git_operation_in_progress(|s| s.starts_with("rebase-apply")),
            Some("am")
        );
    }

    #[test]
    fn rejects_duplicate_and_non_object_marker_fields() {
        let raw = format!(
            "pid=12\npre={}\ntarget={}\nindex_lock=3:42\n",
            "a".repeat(40),
            "b".repeat(40)
        );
        assert!(Marker::parse(&raw).unwrap().lock_predates_move("3:42"));
        assert!(Marker::parse(&(raw + "pid=13\n")).is_none());
        assert!(!is_object_id("../HEAD"));
    }

    #[test]
    fn unrelated_file_survives_and_partial_write_is_preserved() {
        let make = |name: &str, partial| PathEvidence {
            relative: name.into(),
            original: None,
            verified_partial: partial,
            candidates: vec![Some(Blob {
                id: "a".repeat(40),
                mode: 0o100644,
            })],
            current: Some(Blob {
                id: "b".repeat(40),
                mode: 0o100644,
            }),
        };
        let plan = paths_git_wrote(&[make("mine", false), make("partial", true)]).unwrap();
        assert_eq!(plan.untouched, ["mine"]);
        assert_eq!(plan.keep_aside, ["partial"]);
    }
}
