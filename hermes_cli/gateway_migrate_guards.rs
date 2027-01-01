//! Preflight checks only. The host supplies independently resolved owner IDs.
use super::gateway_migrate::MigrationPlan;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn pid_is_other_users(my_uid: u32, owner: Option<u32>) -> bool {
    my_uid != 0 && owner.is_some_and(|uid| uid != my_uid)
}

pub fn gateway_identity(
    home: &Path,
    pid_uid: Option<u32>,
    home_uid: Option<u32>,
    units: &[(bool, Option<PathBuf>, Option<u32>)],
) -> (Option<u32>, PathBuf) {
    let mut uid = pid_uid;
    let mut runtime = home.to_owned();
    let mut system = false;
    for (global, pinned, user) in units {
        if let Some(path) = pinned {
            if runtime == home {
                runtime = path.clone();
            }
        }
        if *global {
            system = true;
            uid = uid.or(*user);
        }
    }
    (if system { uid } else { uid.or(home_uid) }, runtime)
}

pub fn auto_migration_blockers(plan: &MigrationPlan) -> Vec<String> {
    let mut results = Vec::new();
    let primary = &plan.primary;
    let root = primary.home.join("profiles").canonicalize();
    for p in plan.standalone_secondaries() {
        let target = plan.target_service_kind();
        if p.services.len() > 1 || primary.services.len() > 1 {
            results.push(format!("{}: ambiguous service ownership", p.name));
        } else if p.services.first() != target {
            results.push(format!("{}: different service domain", p.name));
        }
        if primary.uid.is_none() && primary.has_system_unit() {
            results.push("unknown default system unit owner".to_owned());
        } else if p.uid.is_none() && p.has_system_unit() {
            results.push(format!("{}: unknown system unit owner", p.name));
        } else if p.uid.zip(primary.uid).is_some_and(|(a, b)| a != b) {
            results.push(format!("{}: different UNIX user", p.name));
        }
        let actual = p.runtime_home.as_ref().unwrap_or(&p.home).canonicalize();
        if !matches!((&root, &actual), (Ok(base), Ok(path)) if path.starts_with(base)) {
            results.push(format!(
                "{}: profile home outside tree or unresolved",
                p.name
            ));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    results.retain(|s| seen.insert(s.clone()));
    results
}

pub fn auto_migration_opted_out(config: &Value) -> bool {
    !crate::tools::mcp::models::parse_boolish(&config["gateway"]["auto_multiplex_migration"], true)
}

#[cfg(unix)]
pub fn masked_default_unit(units: &[PathBuf]) -> Option<&PathBuf> {
    units
        .iter()
        .find(|p| p.is_symlink() && p.canonicalize().is_ok_and(|v| v == Path::new("/dev/null")))
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    GatewaySection {
        auto_multiplex_migration,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresolved_system_user_is_not_the_directory_owner() {
        let unit = (true, Some(PathBuf::from("/other")), None);
        let (user, home) = gateway_identity(Path::new("/home"), None, Some(9), &[unit]);
        assert_eq!(user, None);
        assert_eq!(home, Path::new("/other"));
        assert!(!pid_is_other_users(0, Some(2)));
        assert!(pid_is_other_users(1, Some(2)));
    }

    #[test]
    fn opt_out_from_gateway_section_only() {
        assert!(!auto_migration_opted_out(&serde_json::json!({})));
        assert!(auto_migration_opted_out(
            &serde_json::json!({"gateway":{"auto_multiplex_migration":false}})
        ));
    }
}
