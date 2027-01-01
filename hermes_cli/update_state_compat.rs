//! Local state compatibility checks. A target must be supplied by a trusted
//! build reader. Do not import or execute code from the update candidate.
use super::{
    sqlite_safe_read::connect_tracked,
    update_cmd_common::{record_stop, Receipt},
};
use crate::{
    persistence::sqlite::authority::state_compat::{
        read_state_compat_facts, running_release, StateFacts,
    },
    session_rules::state_compat::{
        assess_state_compatibility, parse_writer_record, release_for, CompatStatus, CompatVerdict,
        StateRelease, REFUSAL_REASON,
    },
};
use rusqlite::OpenFlags;
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const STATE_COMPAT_BLOCKED_EXIT: i32 = 4;
pub const STATE_COMPAT_UNVERIFIED_STOP: &str = "state_compat_unverified";
pub const DEFAULT_TIMEOUT_S: u64 = 5;

#[derive(Debug)]
pub struct ProfileCompatReport {
    pub profile: String,
    pub db_path: PathBuf,
    pub schema_version: Option<i64>,
    pub runtime_epoch: Option<i64>,
    pub declared_features: BTreeSet<String>,
    pub verdict: CompatVerdict,
}

#[derive(Debug)]
pub struct StateCompatReport {
    pub status: CompatStatus,
    pub profiles: Vec<ProfileCompatReport>,
}

impl StateCompatReport {
    pub fn stop_class(&self) -> Option<&'static str> {
        match self.status {
            CompatStatus::Compatible => None,
            CompatStatus::Unverified => Some(STATE_COMPAT_UNVERIFIED_STOP),
            _ => Some(REFUSAL_REASON),
        }
    }

    pub fn exit_code(&self, receipt: Option<&mut dyn Receipt>) -> i32 {
        if let Some(reason) = self.stop_class() {
            record_stop(receipt, reason, None);
            STATE_COMPAT_BLOCKED_EXIT
        } else {
            0
        }
    }
}

fn rank(status: CompatStatus) -> u8 {
    match status {
        CompatStatus::Compatible => 0,
        CompatStatus::Unverified => 1,
        CompatStatus::IncompatibleUpgrade => 2,
        CompatStatus::IncompatibleDowngrade => 3,
    }
}

/// Validate canonical release records produced by StateRelease::to_record.
pub fn parse_target_release(raw: &[u8]) -> Option<StateRelease> {
    let release = parse_writer_record(Some(raw), None)?;
    if release.schema_version < 0
        || release.features.iter().any(|s| {
            s.is_empty()
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
    {
        return None;
    }
    let expected = release_for(release.schema_version, release.features.clone());
    (expected == release).then_some(release)
}

pub fn evaluate_store_facts(facts: &StateFacts, target: &StateRelease) -> CompatVerdict {
    let source = parse_writer_record(facts.writer_raw.as_deref(), facts.schema_version);
    assess_state_compatibility(&facts.declared, source.as_ref(), target)
}

fn read_profile(path: &Path) -> Result<Option<StateFacts>, &'static str> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_file() && meta.len() > 0 => (),
        _ => return Err("state path is not a readable regular database"),
    }
    let db = connect_tracked(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| "cannot open saved state")?;
    db.busy_timeout(Duration::from_secs(DEFAULT_TIMEOUT_S))
        .map_err(|_| "cannot set busy timeout")?;
    let tx = db
        .unchecked_transaction()
        .map_err(|_| "cannot read saved state")?;
    let facts = read_state_compat_facts(&tx).map_err(|_| "cannot verify saved state")?;
    tx.commit()
        .map_err(|_| "cannot complete saved state check")?;
    Ok(Some(facts))
}

pub fn check_profile(
    label: &str,
    home: &Path,
    target: Option<&StateRelease>,
) -> ProfileCompatReport {
    let path = home.join("state.db");
    let mut report = ProfileCompatReport {
        profile: label.into(),
        db_path: path.clone(),
        schema_version: None,
        runtime_epoch: None,
        declared_features: BTreeSet::new(),
        verdict: CompatVerdict {
            source_version: "unknown".into(),
            target_version: target
                .map(|r| r.version.clone())
                .unwrap_or_else(|| "unverified".into()),
            status: CompatStatus::Unverified,
            blocking_features: vec![],
            reason: "cannot verify profile".into(),
        },
    };
    let Some(target) = target else { return report };
    if !home.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return report;
    }
    let Ok(root) = home.canonicalize() else {
        return report;
    };
    match read_profile(&root.join("state.db")) {
        Ok(None) => {
            report.verdict.source_version = "absent".into();
            report.verdict.status = CompatStatus::Compatible;
            report.verdict.reason = "no saved state database yet".into();
        }
        Ok(Some(facts)) => {
            report.verdict = evaluate_store_facts(&facts, target);
            report.schema_version = facts.schema_version;
            report.runtime_epoch = facts.runtime_epoch;
            report.declared_features = facts.declared;
        }
        Err(reason) => report.verdict.reason = reason.into(),
    }
    report
}

pub fn evaluate_profiles(
    profiles: &[(String, PathBuf)],
    target: Option<&StateRelease>,
) -> StateCompatReport {
    let profiles: Vec<_> = profiles
        .iter()
        .map(|(name, home)| check_profile(name, home, target))
        .collect();
    let status = profiles
        .iter()
        .map(|p| p.verdict.status)
        .max_by_key(|s| rank(*s))
        .unwrap_or(CompatStatus::Unverified);
    StateCompatReport { status, profiles }
}

pub fn check_state_compat_for_running_build(profiles: &[(String, PathBuf)]) -> StateCompatReport {
    evaluate_profiles(profiles, Some(&running_release()))
}

pub fn matches_regular_git_modes(value: &str) -> bool {
    matches!(value, "100644" | "100755")
}

pub fn matches_set_mutators(value: &str) -> bool {
    matches!(
        value,
        "add"
            | "clear"
            | "difference_update"
            | "discard"
            | "intersection_update"
            | "pop"
            | "remove"
            | "symmetric_difference_update"
            | "update"
    )
}

crate::native::inputs::required! {
    Facts {
        declared,
        runtime_epoch,
        schema_version,
        writer_raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_writer_and_unknown_targets_block() {
        let facts = StateFacts {
            declared: BTreeSet::new(),
            schema_version: Some(1),
            runtime_epoch: None,
            writer_raw: Some(vec![0]),
        };
        assert_eq!(
            evaluate_store_facts(&facts, &running_release()).status,
            CompatStatus::Unverified
        );
        assert_eq!(evaluate_profiles(&[], None).exit_code(None), 4);
    }

    #[test]
    fn blocked_downgrade_and_release_identity() {
        let target = running_release();
        let bytes = serde_json::to_vec(&target.to_record()).unwrap();
        assert_eq!(parse_target_release(&bytes), Some(target.clone()));
        let facts = StateFacts {
            declared: BTreeSet::from(["future".into()]),
            schema_version: Some(target.schema_version + 1),
            runtime_epoch: None,
            writer_raw: None,
        };
        assert_eq!(
            evaluate_store_facts(&facts, &target).status,
            CompatStatus::IncompatibleDowngrade
        );
    }
}
