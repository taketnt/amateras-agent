//! Update-time migration decisions. Each approved profile has its own host transaction.
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub assume_yes: bool,
    pub gateway_mode: bool,
    pub interactive_terminal: bool,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub version: Option<u64>,
    pub latest: u64,
    pub independent_steps_due: bool,
    pub missing_required: usize,
    pub missing_fields: usize,
    pub legacy_adoption: bool,
}

impl Check {
    pub fn due(&self) -> bool {
        self.version.unwrap_or(0) < self.latest
            || self.version == Some(self.latest) && self.independent_steps_due
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Current,
    Declined,
    FormatOnly,
    Unattended,
    Interactive,
}

pub fn ask_configure_new_options(
    options: Options,
    ask: impl FnOnce(bool) -> Option<String>,
) -> Decision {
    if options.assume_yes || !options.gateway_mode && !options.interactive_terminal {
        return Decision::Unattended;
    }
    let Some(reply) = ask(options.gateway_mode) else {
        return Decision::Declined;
    };
    match reply.trim().to_ascii_lowercase().as_str() {
        "auto" => Decision::Unattended,
        "" | "yes" | "y" if options.gateway_mode => Decision::Unattended,
        "" | "yes" | "y" => Decision::Interactive,
        _ => Decision::Declined,
    }
}

pub fn decide(
    check: &Check,
    options: Options,
    sibling: bool,
    ask: impl FnOnce(bool) -> Option<String>,
) -> Result<Decision, String> {
    if check.version.is_some_and(|v| v > check.latest) {
        return Err("newer configuration version".into());
    }
    if !sibling && (check.missing_required > 0 || check.missing_fields > 0) {
        return Ok(ask_configure_new_options(options, ask));
    }
    Ok(if check.due() {
        Decision::FormatOnly
    } else {
        Decision::Current
    })
}

#[derive(Clone, Debug)]
pub struct Migration {
    pub version: u64,
    pub failed_step: Option<u64>,
    pub notices: Vec<String>,
}

#[derive(Debug)]
pub struct Report {
    pub decision: Decision,
    pub migration: Option<Migration>,
    pub manual_settings: usize,
}

pub trait ConfigHost {
    /// Scope all callbacks to locked, approved local profiles.
    fn inspect(&self, home: &Path) -> Result<Check, String>;
    fn ask(&mut self, gateway_mode: bool) -> Option<String>;
    fn authorize(&self, home: &Path, decision: Decision) -> bool;
    fn migrate(&mut self, home: &Path, decision: Decision) -> Result<Migration, String>;
}

pub fn check_and_apply_config_migration(
    host: &mut impl ConfigHost,
    home: &Path,
    options: Options,
    sibling: bool,
) -> Result<Report, String> {
    let check = host.inspect(home)?;
    let decision = decide(&check, options, sibling, |gateway| host.ask(gateway))?;
    let mut report = Report {
        decision,
        migration: None,
        manual_settings: check.missing_required,
    };
    if matches!(decision, Decision::Current | Decision::Declined) {
        return Ok(report);
    }
    if !host.authorize(home, decision) {
        return Err("configuration migration not approved".into());
    }
    let outcome = host.migrate(home, decision)?;
    let after = host.inspect(home)?;
    if after.version != Some(outcome.version)
        || after.latest != check.latest
        || outcome.version < check.version.unwrap_or(0)
        || outcome.version > check.latest
        || outcome.failed_step.is_none() && after.due()
    {
        return Err("configuration migration could not be verified".into());
    }
    report.manual_settings = after.missing_required;
    report.migration = Some(outcome);
    Ok(report)
}

pub fn migrate_sibling_profile_configs(
    host: &mut impl ConfigHost,
    active: &Path,
    siblings: &[PathBuf],
) -> Vec<(PathBuf, Result<Report, String>)> {
    let Ok(active) = active.canonicalize() else {
        return vec![(active.to_owned(), Err("unresolved active home".into()))];
    };
    let mut seen = std::collections::BTreeSet::from([active]);
    let mut result = Vec::new();
    for path in siblings {
        if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            result.push((path.clone(), Err("invalid sibling profile".into())));
            continue;
        }
        let Ok(home) = path.canonicalize() else {
            result.push((path.clone(), Err("unresolved sibling profile".into())));
            continue;
        };
        if !seen.insert(home.clone()) {
            continue;
        }
        match home.join("config.yaml").symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(meta) if meta.is_file() => (),
            _ => {
                result.push((home, Err("invalid sibling configuration file".into())));
                continue;
            }
        }
        let outcome = check_and_apply_config_migration(host, &home, Options::default(), true);
        result.push((home, outcome));
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repair {
    EmptyCronJobs,
    DegradedCronPrompts,
    RewrittenModelSettings,
}

pub fn restore_snapshot_safety_nets(
    id: &str,
    mut authorize: impl FnMut(Repair, &str) -> bool,
    mut restore_if_needed: impl FnMut(Repair, &str) -> Result<bool, String>,
) -> Vec<(Repair, Result<bool, String>)> {
    if id.is_empty()
        || matches!(id, "." | "..")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return vec![];
    }
    [
        Repair::EmptyCronJobs,
        Repair::DegradedCronPrompts,
        Repair::RewrittenModelSettings,
    ]
    .into_iter()
    .filter(|&r| authorize(r, id))
    .map(|r| (r, restore_if_needed(r, id)))
    .collect()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Results {
        failed_step,
    }
}

crate::native::inputs::required! {
    Field {
        key,
    }
    Results {
        config_added,
        env_added,
        failed_step,
        warnings,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    It {
        description || "",
    }
}

crate::native::inputs::checks! {
    Results {
        failed_step_is_not_null ["failed_step"] ne => null,
        failed_step_is_null ["failed_step"] eq => null,
    }
}

crate::native::inputs::normalized! {
    It {
        description_strip ["description"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_sibling_prompt_or_assumed_gateway_consent() {
        let check = Check {
            version: Some(12),
            latest: 13,
            independent_steps_due: false,
            missing_required: 1,
            missing_fields: 0,
            legacy_adoption: false,
        };
        assert_eq!(
            decide(&check, Options::default(), true, |_| panic!()).unwrap(),
            Decision::FormatOnly
        );
        let opts = Options {
            gateway_mode: true,
            ..Default::default()
        };
        assert_eq!(
            decide(&check, opts, false, |_| None).unwrap(),
            Decision::Declined
        );
        assert_eq!(
            decide(&check, opts, false, |_| Some("yes".into())).unwrap(),
            Decision::Unattended
        );
    }

    #[test]
    fn repairs_need_each_authorization() {
        let calls = restore_snapshot_safety_nets(
            "backup",
            |r, _| r == Repair::DegradedCronPrompts,
            |_, _| Ok(true),
        );
        assert_eq!(calls.len(), 1);
        assert!(restore_snapshot_safety_nets("../home", |_, _| true, |_, _| panic!()).is_empty());
    }
}
