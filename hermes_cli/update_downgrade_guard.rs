//! Check gateway history before accepting a source downgrade. All Git evidence
//! comes from a read-only, non-fetching host snapshot.
use crate::persistence::sqlite::admin::store::{SQLiteStoreAdmin, StoreAdmin};
use std::path::{Path, PathBuf};

pub const SCHEMA_SOURCES: &[&str] = &[
    "hermes_state*.rs",
    "hermes_agent/hermes_state*.rs",
    "hermes_agent/hermes_state/*.rs",
    "persistence/sqlite/_schema_ddl.rs",
    "persistence/sqlite/authority/*.rs",
    "persistence/sqlite/workers/*.rs",
];

pub fn saved_state_way_back(blockers: &[String]) -> &'static str {
    if blockers.is_empty() {
        "Restore the state from before the update."
    } else {
        "Return to the release that wrote this state and finish or cancel pending work, or restore the pre-update state."
    }
}

pub fn defines_runtime<'a>(sources: impl IntoIterator<Item = &'a str>) -> bool {
    sources
        .into_iter()
        .any(|s| s.contains("CREATE TABLE IF NOT EXISTS session_admissions"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Absent,
    Partial,
    Complete,
}

pub fn local_presence(listing: Option<&str>) -> Presence {
    let mut lines = listing.unwrap_or_default().lines();
    if lines
        .next()
        .is_none_or(|line| line.is_empty() || line.starts_with('?'))
    {
        Presence::Absent
    } else if lines.any(|line| line.starts_with('?')) {
        Presence::Partial
    } else {
        Presence::Complete
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TargetEvidence {
    pub presence: Presence,
    pub forward: bool,
    /// None means the checked-out schema could not be examined.
    pub runtime_defined: Option<bool>,
    pub cached_predates_runtime: Option<bool>,
}

pub fn target_predates_runtime(target: TargetEvidence) -> Option<bool> {
    if target.presence != Presence::Absent && target.forward {
        return Some(false);
    }
    if target.presence == Presence::Complete {
        if let Some(defined) = target.runtime_defined {
            return Some(!defined);
        }
    }
    target.cached_predates_runtime
}

#[derive(Clone, Debug)]
pub struct ProfileStore {
    pub name: String,
    pub db: PathBuf,
    pub snapshots: PathBuf,
}

fn regular(path: &Path) -> Result<bool, String> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err("Expected a regular state database".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Cannot inspect state database".into()),
    }
}

pub fn has_ledger_rows(path: &Path) -> Result<bool, String> {
    if !regular(path)? {
        return Ok(false);
    }
    <SQLiteStoreAdmin as StoreAdmin>::has_runtime_ledger_rows(path)
        .map_err(|_| "Cannot check gateway runtime history".into())
}

pub fn pre_runtime_snapshot(root: &Path) -> Option<String> {
    if root.is_symlink() {
        return None;
    }
    let mut names: Vec<_> = root
        .read_dir()
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|s| {
            !s.starts_with('.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        .collect();
    names.sort_unstable();
    names.into_iter().rev().find(|name| {
        let db = root.join(name).join("state.db");
        regular(&db) == Ok(true)
            && matches!(
                <SQLiteStoreAdmin as StoreAdmin>::has_runtime_ledger_table(&db),
                Ok(false)
            )
    })
}

pub fn would_refuse(profiles: &[ProfileStore], target: TargetEvidence) -> Result<bool, String> {
    for profile in profiles {
        if has_ledger_rows(&profile.db)? {
            return target_predates_runtime(target)
                .ok_or_else(|| "Target runtime compatibility is unknown".into());
        }
    }
    Ok(false)
}

pub fn downgrade_refusal(
    profiles: &[ProfileStore],
    target: TargetEvidence,
    reference: &str,
) -> Result<Option<String>, String> {
    if !would_refuse(profiles, target)? {
        return Ok(None);
    }
    let label: String = reference
        .chars()
        .filter(|c| !c.is_control())
        .take(12)
        .collect();
    let mut lines = vec![format!(
        "Refusing {label}. The selected release predates gateway session history."
    )];
    for profile in profiles {
        if !has_ledger_rows(&profile.db)? {
            continue;
        }
        let name = &profile.name;
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || name.starts_with('-')
        {
            return Err("Invalid profile name".into());
        }
        let command = if name.is_empty() || name == "default" {
            "amateras".to_owned()
        } else {
            format!("amateras -p {name}")
        };
        let hint = match pre_runtime_snapshot(&profile.snapshots) {
            Some(id) => format!("Use {command} and /backup snapshot restore {id}."),
            None => {
                format!("Restore a complete pre-update backup using {command} import <backup.zip>.")
            }
        };
        lines.push(format!(
            "{} contains gateway history. {hint}",
            profile.db.display()
        ));
    }
    lines.push("Newer sessions are absent from older backups.".into());
    Ok(Some(lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_objects_are_not_evidence_of_an_older_schema() {
        let mut target = TargetEvidence {
            presence: local_presence(Some("abc\n?def")),
            forward: false,
            runtime_defined: Some(false),
            cached_predates_runtime: None,
        };
        assert_eq!(target_predates_runtime(target), None);
        target.forward = true;
        assert_eq!(target_predates_runtime(target), Some(false));
        target.presence = local_presence(Some("?abc"));
        assert_eq!(target_predates_runtime(target), None);
        target.cached_predates_runtime = Some(true);
        assert_eq!(target_predates_runtime(target), Some(true));
    }

    #[test]
    fn ledger_inspection_is_read_only() {
        let root = std::env::temp_dir().join(format!("amateras-downgrade-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let db = root.join("state.db");
        assert_eq!(has_ledger_rows(&db), Ok(false));
        assert!(!db.exists());
        std::fs::remove_dir(root).unwrap();
    }
}
