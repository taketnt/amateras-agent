//! Conservative local Git maintenance. File mutations require host approval and revalidation.
use super::update_cmd_git::is_object_id;
use std::collections::{BTreeMap, BTreeSet};

pub const STALE_LOCK_MIN_AGE_SECONDS: f64 = 600.0;
pub const LOCK_NAMES: &[&str] = &["shallow.lock", "index.lock", "HEAD.lock", "MERGE_HEAD.lock"];
pub const OBJECT_STORE_LOCK_NAMES: &[&str] = &[
    "objects/info/commit-graph.lock",
    "objects/info/commit-graphs/commit-graph-chain.lock",
    "objects/pack/multi-pack-index.lock",
    "objects/pack/multi-pack-index.d/multi-pack-index-chain.lock",
];
pub const TREE0_MAINTENANCE_OFF: &[(&str, &str)] = &[
    ("maintenance.commit-graph.enabled", "false"),
    ("gc.writeCommitGraph", "false"),
    ("fetch.writeCommitGraph", "false"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sweep {
    AllLocks,
    ObjectStore,
    TemporaryPacks,
    DeadIndex,
    DeadFetch,
}

pub struct Candidate {
    pub relative: String,
    pub modified: f64,
    pub identity: String,
    pub regular_no_symlinks: bool,
}

pub struct Receipt {
    pub update_id: String,
    pub started_at: f64,
    pub outcome: String,
    pub owner_alive: Option<bool>,
}

impl Receipt {
    fn interrupted(&self) -> bool {
        matches!(self.outcome.as_str(), "running" | "interrupted")
    }
}

pub fn killed_update_owns(written: f64, receipts: &[Receipt]) -> bool {
    if !written.is_finite() {
        return false;
    }
    let mut runs = BTreeMap::<&str, &Receipt>::new();
    for receipt in receipts {
        if !receipt.started_at.is_finite() || receipt.started_at > written {
            continue;
        }
        if receipt.update_id.is_empty() {
            return false;
        }
        if let Some(old) = runs.get(receipt.update_id.as_str()) {
            if old.started_at != receipt.started_at {
                return false;
            }
            if !old.interrupted() || (receipt.interrupted() && old.owner_alive != Some(false)) {
                continue;
            }
        }
        runs.insert(&receipt.update_id, receipt);
    }
    let Some(last) = runs
        .values()
        .max_by(|a, b| a.started_at.total_cmp(&b.started_at))
    else {
        return false;
    };
    last.interrupted()
        && last.owner_alive == Some(false)
        && runs
            .values()
            .filter(|r| r.started_at == last.started_at)
            .count()
            == 1
}

fn ref_lock(name: &str) -> bool {
    name == "packed-refs.lock" || (name.starts_with("refs/") && name.ends_with(".lock"))
}

fn temporary(name: &str) -> bool {
    let Some((dir, file)) = name.rsplit_once('/') else {
        return false;
    };
    match dir {
        "objects/pack" => ["tmp_pack_", "tmp_idx_", "tmp_rev_", "tmp_mtimes_", ".tmp-"]
            .iter()
            .any(|p| file.starts_with(*p)),
        "objects/info/commit-graphs" => file.starts_with("tmp_graph_"),
        _ => false,
    }
}

pub fn eligible(kind: Sweep, candidate: &Candidate) -> bool {
    let name = candidate.relative.as_str();
    if !candidate.regular_no_symlinks
        || candidate.identity.is_empty()
        || !candidate.modified.is_finite()
        || name.contains(['\\', ':'])
        || name.chars().any(char::is_control)
        || name.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return false;
    }
    match kind {
        Sweep::AllLocks => {
            LOCK_NAMES.contains(&name) || OBJECT_STORE_LOCK_NAMES.contains(&name) || ref_lock(name)
        }
        Sweep::ObjectStore => OBJECT_STORE_LOCK_NAMES.contains(&name),
        Sweep::TemporaryPacks => temporary(name),
        Sweep::DeadIndex => name == "index.lock",
        Sweep::DeadFetch => name == "shallow.lock" || ref_lock(name),
    }
}

/// Implementations must scope observations and receipts to the same verified Git directory.
pub trait LockHost {
    fn git_running(&self) -> Option<bool>;
    fn interrupted_move(&self) -> Option<bool>;
    fn approved(&self, kind: Sweep, candidate: &Candidate) -> bool;
    /// Recheck the file fingerprint, no-follow ancestry and process liveness under exclusion.
    fn remove_if_unchanged(&mut self, candidate: &Candidate) -> bool;
}

pub fn sweep(
    host: &mut impl LockHost,
    kind: Sweep,
    entries: &[Candidate],
    receipts: &[Receipt],
    now: f64,
    min_age: Option<f64>,
) -> Vec<String> {
    let mut removed = Vec::new();
    let age = min_age.unwrap_or(STALE_LOCK_MIN_AGE_SECONDS);
    if !age.is_finite()
        || age < 0.0
        || !now.is_finite()
        || host.git_running() != Some(false)
        || host.interrupted_move() != Some(false)
    {
        return removed;
    }
    for entry in entries {
        if !eligible(kind, entry) || entry.modified > now {
            continue;
        }
        if matches!(kind, Sweep::DeadIndex | Sweep::DeadFetch) {
            if !killed_update_owns(entry.modified, receipts) {
                continue;
            }
        } else if entry.modified >= now - age {
            continue;
        }
        if !host.approved(kind, entry) {
            continue;
        }
        if host.git_running() != Some(false) || host.interrupted_move() != Some(false) {
            break;
        }
        if host.remove_if_unchanged(entry) {
            removed.push(entry.relative.clone());
        } else if matches!(kind, Sweep::DeadIndex | Sweep::DeadFetch) {
            break;
        }
    }
    removed
}

pub fn is_partial_clone_pack_objects_crash(stderr: &str) -> bool {
    stderr.contains("should_include_obj should only be called on existing objects")
        && [
            "pack-objects died of signal 6",
            "could not finish pack-objects to repack local links",
            "fetch-pack: invalid index-pack output",
        ]
        .iter()
        .any(|s| stderr.contains(*s))
}

pub fn git_version(output: &str) -> Option<(u32, u32)> {
    let version = output
        .split_whitespace()
        .find(|s| s.as_bytes().first().is_some_and(u8::is_ascii_digit))?;
    let mut parts = version.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Only propose additions proven reachable through reflogs with demonstrably missing parents.
/// The host must verify both normal and reflog walks, restoring the exact prior bytes on failure.
pub fn repaired_shallow_boundaries(
    original: &[u8],
    walk_failed: bool,
    reflog_tips: &BTreeSet<String>,
    missing_parents: &BTreeSet<String>,
) -> Option<Vec<u8>> {
    if !walk_failed {
        return None;
    }
    let text = std::str::from_utf8(original)
        .ok()?
        .trim_start_matches('\u{feff}');
    let old: BTreeSet<_> = text.lines().filter(|s| !s.is_empty()).collect();
    if old.is_empty() || old.iter().any(|s| !is_object_id(s)) {
        return None;
    }
    let mut next = original.to_vec();
    for id in reflog_tips.intersection(missing_parents) {
        if !is_object_id(id) || old.contains(id.as_str()) {
            continue;
        }
        if !next.ends_with(b"\n") {
            next.push(b'\n');
        }
        next.extend_from_slice(id.as_bytes());
        next.push(b'\n');
    }
    (next.len() != original.len()).then_some(next)
}

crate::native::inputs::fields! {
    RunKwargs {
        creationflags => 0,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        cmdline,
        cwd,
        environ,
        pid,
    }
    Record {
        outcome,
        started_at,
        update_id,
    }
}

pub const TAG_REFRESH_TIMEOUT_SECONDS: usize = 30;
pub const HISTORY_FETCH_TIMEOUT_SECONDS: usize = 900;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        outcome,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Local {
        maintenance_commit_graph_enabled ["maintenance.commit-graph.enabled"],
    }
}

crate::native::inputs::edits! {
    RunKwargs {
        pop_env remove ["env"] => null,
    }
}

crate::native::inputs::assign! {
    RunKwargs {
        set_creationflags ["creationflags"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_store_never_owns_the_index() {
        let mut entry = Candidate {
            relative: "index.lock".into(),
            modified: 1.0,
            identity: "inode".into(),
            regular_no_symlinks: true,
        };
        assert!(!eligible(Sweep::ObjectStore, &entry));
        assert!(eligible(Sweep::DeadIndex, &entry));
        entry.relative = "refs/../index.lock".into();
        assert!(!eligible(Sweep::AllLocks, &entry));
    }

    #[test]
    fn terminal_receipt_wins_and_later_retry_does_not_own_the_lock() {
        let make = |id: &str, start: f64, outcome: &str| Receipt {
            update_id: id.into(),
            started_at: start,
            outcome: outcome.into(),
            owner_alive: Some(false),
        };
        let mut records = vec![make("a", 1.0, "running"), make("b", 3.0, "failed")];
        assert!(killed_update_owns(2.0, &records));
        records.push(make("a", 1.0, "complete"));
        assert!(!killed_update_owns(2.0, &records));
    }

    #[test]
    fn shallow_repair_only_appends_missing_reflog_tips() {
        let old = "a".repeat(40);
        let tips = BTreeSet::from(["b".repeat(40)]);
        let missing = BTreeSet::from(["b".repeat(40), "c".repeat(40)]);
        let repaired = repaired_shallow_boundaries(old.as_bytes(), true, &tips, &missing).unwrap();
        assert_eq!(repaired.len(), 82);
        assert_eq!(git_version("git version 2.50.1"), Some((2, 50)));
    }
}
