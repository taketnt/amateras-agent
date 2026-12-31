//! Local write guards. Filesystem mutation and account lookup remain host responsibilities.
use super::gateway_service_owner::{ServiceOperation, UnitAccount};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

pub const UNKNOWN_ACCOUNT: &str = "the unit's account";

pub fn write_account_here<'a>(operation: &'a ServiceOperation, home: &Path) -> Option<&'a str> {
    match operation.foreign_service_home_account(home) {
        Some("the service's account") => Some(UNKNOWN_ACCOUNT),
        owner => owner,
    }
}

pub fn settings_read_only(operation: &ServiceOperation, home: &Path) -> bool {
    write_account_here(operation, home).is_some()
}

pub fn timeout_config(
    operation: &ServiceOperation,
    home: &Path,
    read_raw: impl FnOnce() -> Value,
    read_local: impl FnOnce(&Path) -> Option<Value>,
) -> Value {
    if settings_read_only(operation, home) {
        read_local(home)
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    } else {
        read_raw()
    }
}

pub fn api_server_config(
    operation: &ServiceOperation,
    home: &Path,
    load: impl FnOnce() -> Value,
) -> Option<Value> {
    if settings_read_only(operation, home) {
        return None;
    }
    load().pointer("/platforms/api_server").cloned()
}

pub fn skips_write(
    op: &mut ServiceOperation,
    home: &Path,
    what: &str,
    notice: impl FnOnce(&str),
) -> bool {
    if !settings_read_only(op, home) {
        return false;
    }
    if op.noted.insert(what.to_owned()) {
        notice("Skipped a write to a service home owned by another or unknown account.");
    }
    true
}

pub fn running_gateway_pid(
    operation: &ServiceOperation,
    home: &Path,
    may_cleanup: bool,
    probe: impl FnOnce(bool) -> Option<u32>,
) -> Option<u32> {
    probe(may_cleanup && !settings_read_only(operation, home)).filter(|pid| *pid > 0)
}

pub fn refuse_unconfirmed_stop(operation: &ServiceOperation, home: &Path) -> bool {
    settings_read_only(operation, home)
}

pub fn account_to_regenerate(account: &UnitAccount) -> Option<&str> {
    if account.dynamic || account.uid.is_none() {
        return None;
    }
    if account.user.is_empty() {
        return (account.uid == Some(0)).then_some("root");
    }
    let name = account.user.as_str();
    if name.bytes().all(|b| b.is_ascii_digit()) {
        return (name.parse::<u32>().ok() == account.uid).then_some(name);
    }
    let bare = name.strip_suffix('$').unwrap_or(name);
    (bare.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && bare
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)))
    .then_some(name)
}

pub fn require_known_unit_account(
    system: bool,
    account: Option<&UnitAccount>,
) -> Result<(), &'static str> {
    if system && account.and_then(account_to_regenerate).is_none() {
        Err("refusing to rewrite service with unknown account")
    } else {
        Ok(())
    }
}

pub struct Directory {
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
    pub real_directory: bool,
}

/// Caller supplies no-follow metadata and group membership from the same host.
/// The host must repeat validation under directory handles before publication.
pub fn launcher_root(
    root: &Path,
    caller_uid: u32,
    target_uid: u32,
    groups: &BTreeSet<u32>,
    mut inspect: impl FnMut(&Path) -> Result<Option<Directory>, &'static str>,
) -> Result<(PathBuf, PathBuf), &'static str> {
    if !root.is_absolute() || root.components().any(|c| c == Component::ParentDir) {
        return Err("invalid launcher root");
    }
    let output = root.join(".amateras").join("bin");
    let mut missing = false;
    let mut writable = false;
    for path in output.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let Some(info) = inspect(path)? else {
            if root.starts_with(path) || writable {
                return Err("untrusted launcher parent");
            }
            missing = true;
            continue;
        };
        if missing || !info.real_directory || !(info.uid == 0 || info.uid == caller_uid) {
            return Err("untrusted launcher directory");
        }
        let is_group = groups.contains(&info.gid);
        writable = info.mode & 0o002 != 0 || is_group && info.mode & 0o020 != 0;
        if writable && (info.mode & 0o1000 == 0 || path == output) {
            return Err("writable launcher path");
        }
        let search = if info.uid == target_uid {
            0o100
        } else if is_group {
            0o010
        } else {
            0o001
        };
        if target_uid != 0 && info.mode & search == 0 {
            return Err("service account cannot enter launcher directory");
        }
    }
    Ok((root.to_owned(), output))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_never_loads_remote_settings() {
        let dir = std::env::temp_dir();
        let mut op = ServiceOperation::new(&dir, 12).unwrap();
        op.note_system_unit_home("unit", &dir, || UnitAccount {
            user: "".into(),
            uid: None,
            dynamic: true,
        })
        .unwrap();
        assert!(api_server_config(&op, &dir, || panic!("foreign")).is_none());
        assert_eq!(
            timeout_config(&op, &dir, || panic!("foreign"), |_| None),
            json!({})
        );
        assert_eq!(
            running_gateway_pid(&op, &dir, true, |cleanup| {
                assert!(!cleanup);
                Some(2)
            }),
            Some(2)
        );
        assert!(skips_write(&mut op, &dir, "test", |_| {}));
        assert!(skips_write(&mut op, &dir, "test", |_| panic!("duplicate")));
    }

    #[test]
    fn deny_unsafe_launcher_parent() {
        let dir = std::env::temp_dir();
        assert!(
            launcher_root(&dir, 1, 2, &BTreeSet::new(), |_| Ok(Some(Directory {
                uid: 0,
                gid: 0,
                mode: 0o777,
                real_directory: true,
            })))
            .is_err()
        );
        assert!(require_known_unit_account(true, None).is_err());
    }
}
