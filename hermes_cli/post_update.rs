//! Explicitly authorized local post-update steps. No package or skill downloads.
use super::{
    backup_integrity::{verify_offline, DEFAULT_INTEGRITY_CHECK_MAX_BYTES},
    update_cmd_config::{ConfigHost, Decision},
};
use std::path::{Path, PathBuf};

pub fn backup_path(path: &Path, stamp: &str) -> Result<PathBuf, String> {
    if stamp.is_empty()
        || !stamp
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'T' | b'Z'))
    {
        return Err("invalid backup stamp".into());
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("invalid backup file")?;
    for index in 0..1000 {
        let suffix = if index == 0 {
            String::new()
        } else {
            format!(".{index}")
        };
        let candidate = path.with_file_name(format!("{name}.bak-{stamp}{suffix}"));
        match candidate.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Err(_) => return Err("cannot inspect backup destination".into()),
            Ok(_) => (),
        }
    }
    Err("backup path exhausted".into())
}

pub trait TransactionHost: ConfigHost {
    type Snapshot;
    /// Requires an authorized local migration transaction, covering rollback.
    /// Preserve existing files privately and record absent files for rollback.
    fn backup_existing(&mut self, home: &Path) -> Result<Self::Snapshot, String>;
    fn restore_backups(&mut self, home: &Path, backup: &Self::Snapshot) -> Result<(), String>;
    fn drop_unchanged_backups(&mut self, home: &Path, backup: &Self::Snapshot);
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Skipped(&'static str),
    Complete,
    Partial { version: u64, failed_step: u64 },
}

pub fn step_migrate_config(
    host: &mut impl TransactionHost,
    home: &Path,
) -> Result<Outcome, String> {
    let before = host.inspect(home)?;
    if before.version.is_some_and(|v| v > before.latest) {
        return Err("newer configuration".into());
    }
    if !before.due() {
        return Ok(Outcome::Skipped("up-to-date"));
    }
    if before.version.unwrap_or(0) < 12 && !(before.version.is_none() && before.legacy_adoption) {
        return Ok(Outcome::Skipped("below-support-floor"));
    }
    if !host.authorize(home, Decision::FormatOnly) {
        return Err("migration transaction not authorized".into());
    }
    let backup = host.backup_existing(home)?;
    let migrated = host.migrate(home, Decision::FormatOnly).and_then(|result| {
        let after = host.inspect(home)?;
        if after.version != Some(result.version)
            || after.latest != before.latest
            || result.version < before.version.unwrap_or(0)
            || result.version > before.latest
        {
            return Err("migration stamp mismatch".into());
        }
        if let Some(step) = result.failed_step {
            return Ok(Outcome::Partial {
                version: result.version,
                failed_step: step,
            });
        }
        if after.due() {
            return Err("migration did not finish".into());
        }
        Ok(Outcome::Complete)
    });
    match migrated {
        Err(e) => {
            host.restore_backups(home, &backup)
                .map_err(|_| "migration and rollback failed; keep backup")?;
            Err(e)
        }
        Ok(result) => {
            host.drop_unchanged_backups(home, &backup);
            Ok(result)
        }
    }
}

pub fn step_state_db_guard(home: &Path) -> Result<Outcome, String> {
    if !home.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("invalid profile home".into());
    }
    let path = home.join("state.db");
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Outcome::Skipped("no-state-db"))
        }
        Ok(m) if m.is_file() && m.len() <= DEFAULT_INTEGRITY_CHECK_MAX_BYTES => (),
        _ => return Err("database verification unavailable".into()),
    }
    if verify_offline(&path, true, DEFAULT_INTEGRITY_CHECK_MAX_BYTES)["valid"] == true {
        Ok(Outcome::Complete)
    } else {
        Err("state integrity check failed".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    MigrateConfig,
    StateDbGuard,
    DropLivePluginCatalog,
    ExposeCli,
    RebuildLocalPluginDependencies,
}

pub const HOME_STEPS: &[Step] = &[
    Step::MigrateConfig,
    Step::StateDbGuard,
    Step::DropLivePluginCatalog,
    Step::ExposeCli,
    Step::RebuildLocalPluginDependencies,
];

pub fn selected_steps(scope: &str) -> Result<&'static [Step], String> {
    match scope {
        "home" | "all" => Ok(HOME_STEPS),
        "plugin-deps" => Ok(&[Step::RebuildLocalPluginDependencies]),
        "machine" => Ok(&[]),
        _ => Err("invalid update scope".into()),
    }
}

pub fn run_steps(
    steps: &[Step],
    mut allowed: impl FnMut(Step) -> bool,
    mut execute: impl FnMut(Step) -> Result<Outcome, String>,
) -> Vec<(Step, Result<Outcome, String>)> {
    steps
        .iter()
        .map(|&step| {
            let outcome = if allowed(step) {
                execute(step)
            } else {
                Err("step not authorized".into())
            };
            (step, outcome)
        })
        .collect()
}

pub fn exit_code(results: &[(Step, Result<Outcome, String>)]) -> i32 {
    i32::from(
        results
            .iter()
            .any(|(_, result)| matches!(result, Err(_) | Ok(Outcome::Partial { .. }))),
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Res {
        error,
        ok,
        skipped,
    }
    Result {
        copied || [],
        message => "unknown error",
        updated || [],
        valid,
    }
    Results {
        failed_step,
        notices,
    }
}

crate::native::inputs::required! {
    Results {
        failed_warning,
    }
}

crate::native::inputs::checks! {
    Result {
        has_valid ["valid"] truthy,
        valid_is_null ["valid"] eq => null,
    }
}

#[cfg(test)]
mod tests {
    use super::super::update_cmd_config::{Check, Migration};
    use super::*;

    struct Fake {
        restored: bool,
    }

    impl ConfigHost for Fake {
        fn inspect(&self, _: &Path) -> Result<Check, String> {
            Ok(Check {
                version: Some(12),
                latest: 13,
                independent_steps_due: false,
                missing_required: 0,
                missing_fields: 0,
                legacy_adoption: false,
            })
        }
        fn ask(&mut self, _: bool) -> Option<String> {
            panic!()
        }
        fn authorize(&self, _: &Path, _: Decision) -> bool {
            true
        }
        fn migrate(&mut self, _: &Path, _: Decision) -> Result<Migration, String> {
            Ok(Migration {
                version: 13,
                failed_step: None,
                notices: vec![],
            })
        }
    }
    impl TransactionHost for Fake {
        type Snapshot = ();
        fn backup_existing(&mut self, _: &Path) -> Result<(), String> {
            Ok(())
        }
        fn restore_backups(&mut self, _: &Path, _: &()) -> Result<(), String> {
            self.restored = true;
            Ok(())
        }
        fn drop_unchanged_backups(&mut self, _: &Path, _: &()) {
            panic!()
        }
    }

    #[test]
    fn false_success_rolled_back() {
        let mut host = Fake { restored: false };
        assert!(step_migrate_config(&mut host, Path::new("test")).is_err());
        assert!(host.restored);
    }

    #[test]
    fn failed_steps_do_not_swallow_later_results() {
        let result = run_steps(
            HOME_STEPS,
            |s| s == Step::StateDbGuard,
            |_| Ok(Outcome::Complete),
        );
        assert_eq!(exit_code(&result), 1);
        assert_eq!(result[1].1, Ok(Outcome::Complete));
    }
}
