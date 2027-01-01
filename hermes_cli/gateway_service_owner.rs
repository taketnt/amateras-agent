//! Service ownership is scoped to one operation; no process environment is changed.
use super::gateway_launcher_viability::{definition_launcher_failure, Activation, Scope};
use super::gateway_service_writes::UNKNOWN_ACCOUNT;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

pub fn service_definition_homes(definition: &str) -> Vec<String> {
    let mut homes = Vec::new();
    for tail in definition.split("AMATERAS_HOME=").skip(1) {
        let tail = tail.trim_start();
        let raw = if let Some(s) = tail.strip_prefix('"') {
            s.split('"').next().unwrap_or_default()
        } else {
            tail.split(['"', '\r', '\n']).next().unwrap_or_default()
        };
        homes.push(raw.trim().trim_matches('\'').to_owned());
    }
    for tail in definition.split("<key>AMATERAS_HOME</key>").skip(1) {
        if let Some((value, _)) = tail
            .trim_start()
            .strip_prefix("<string>")
            .and_then(|s| s.split_once("</string>"))
        {
            homes.push(
                value
                    .trim()
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\"")
                    .replace("&apos;", "'")
                    .replace("&amp;", "&"),
            );
        }
    }
    for tail in definition.split("Item(\"AMATERAS_HOME\")").skip(1) {
        if let Some(value) = tail
            .trim_start()
            .strip_prefix('=')
            .and_then(|s| s.trim_start().strip_prefix('"'))
            .and_then(|s| s.split_once('"'))
        {
            homes.push(value.0.trim().to_owned());
        }
    }
    homes
}

pub fn service_definition_launchers(definition: &str) -> Vec<String> {
    let mut out = Vec::new();
    for s in definition.split('"').skip(1).step_by(2) {
        let path = s.to_ascii_lowercase();
        let drive = matches!(path.as_bytes(), [b'a'..=b'z', b':', b'/' | b'\\', ..]);
        if (path.starts_with('/') || path.starts_with("\\\\") || drive)
            && !path.contains(['\n', '\r'])
            && (path.ends_with(".vbs") || path.ends_with(".cmd"))
            && !out.iter().any(|item| item == s)
        {
            out.push(s.to_owned());
        }
    }
    out
}

pub fn pinned_home(definition: &str) -> Option<PathBuf> {
    let homes = service_definition_homes(definition);
    let first = homes.first()?;
    if definition.matches("AMATERAS_HOME").count() != homes.len()
        || homes.iter().any(|s| s != first)
        || !Path::new(first).is_absolute()
        || first.chars().any(char::is_control)
    {
        return None;
    }
    Some(PathBuf::from(first))
}

fn resolved(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || !path.is_dir() {
        return None;
    }
    path.canonicalize().ok()
}

pub fn definition_belongs_to_home(existing: Option<&str>, home: &Path) -> bool {
    let Some(target) = resolved(home) else {
        return false;
    };
    match existing {
        None => true,
        Some(text) => pinned_home(text)
            .and_then(|p| resolved(&p))
            .is_some_and(|p| p == target),
    }
}

pub fn temp_home_in_service_definition(definition: &str) -> Option<String> {
    let temp = std::env::temp_dir();
    let roots = [
        temp.as_path(),
        Path::new("/tmp"),
        Path::new("/var/tmp"),
        Path::new("/private/tmp"),
        Path::new("/private/var/tmp"),
    ];
    service_definition_homes(definition).into_iter().find(|s| {
        let raw = Path::new(s);
        let canonical = raw.canonicalize().unwrap_or_else(|_| raw.to_owned());
        roots.iter().any(|root| {
            raw.starts_with(root)
                || canonical.starts_with(root)
                || root.canonicalize().is_ok_and(|p| canonical.starts_with(p))
        })
    })
}

pub fn refuse_service_write<'a>(
    definition: &str,
    scope: &Scope,
    observe: impl FnOnce(&Scope) -> Activation<'a>,
) -> bool {
    !definition_belongs_to_home(Some(definition), &scope.home)
        || temp_home_in_service_definition(definition).is_some()
        || definition_launcher_failure(definition, scope, observe).is_some()
}

#[derive(Clone, Debug)]
pub struct UnitAccount {
    pub user: String,
    pub uid: Option<u32>,
    pub dynamic: bool,
}

impl UnitAccount {
    pub fn foreign_account(&self, caller_uid: u32) -> Option<String> {
        if self.dynamic
            || self.uid.is_none()
            || self.user.chars().any(char::is_control)
            || (self.user.is_empty() && self.uid != Some(0))
        {
            Some(UNKNOWN_ACCOUNT.into())
        } else if self.uid == Some(caller_uid) {
            None
        } else if self.user.is_empty() {
            Some("root".into())
        } else {
            Some(self.user.clone())
        }
    }
}

pub struct ServiceOperation {
    caller_uid: u32,
    own_home: PathBuf,
    accounts: BTreeMap<String, UnitAccount>,
    homes: BTreeMap<PathBuf, (PathBuf, Option<String>)>,
    pub(super) noted: BTreeSet<String>,
}

impl ServiceOperation {
    pub fn new(home: &Path, caller_uid: u32) -> Result<Self, &'static str> {
        Ok(Self {
            caller_uid,
            own_home: resolved(home).ok_or("unresolved service home")?,
            accounts: BTreeMap::new(),
            homes: BTreeMap::new(),
            noted: BTreeSet::new(),
        })
    }

    pub fn note_system_unit_home(
        &mut self,
        name: &str,
        home: &Path,
        query: impl FnOnce() -> UnitAccount,
    ) -> Result<(), &'static str> {
        let target = resolved(home).ok_or("unknown service home")?;
        let account = self.accounts.entry(name.into()).or_insert_with(query);
        let mut foreign = account.foreign_account(self.caller_uid);
        let keys = [home.to_owned(), target.clone()];
        for key in &keys {
            if let Some((prior, owner)) = self.homes.get(key) {
                if *prior != target {
                    foreign = Some(UNKNOWN_ACCOUNT.to_owned());
                } else if owner.is_some() {
                    foreign = owner.clone();
                }
            }
        }
        for key in keys {
            self.homes.insert(key, (target.clone(), foreign.clone()));
        }
        Ok(())
    }

    pub fn foreign_service_home_account(&self, home: &Path) -> Option<&str> {
        if home.components().any(|c| matches!(c, Component::ParentDir)) {
            return Some(UNKNOWN_ACCOUNT);
        }
        let Some(target) = resolved(home) else {
            return Some(UNKNOWN_ACCOUNT);
        };
        let mut known = false;
        for key in [home, target.as_path()] {
            if let Some((expected, owner)) = self.homes.get(key) {
                known = true;
                if *expected != target {
                    return Some(UNKNOWN_ACCOUNT);
                }
                if let Some(user) = owner {
                    return Some(user);
                }
            }
        }
        (!known && target != self.own_home).then_some(UNKNOWN_ACCOUNT)
    }

    pub fn reads_local_config_only(&self, home: &Path, uid: Option<u32>) -> bool {
        self.foreign_service_home_account(home).is_some()
            || uid.is_some_and(|u| u != self.caller_uid)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        environment_variables ["EnvironmentVariables"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Shown {
        dynamic_user ["DynamicUser"],
        user ["User"],
    }
}

crate::native::inputs::checks! {
    Shown {
        dynamic_user_is_not_no ["DynamicUser"] ne => "no",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_definitions_and_reject_ambiguity() {
        let s = "Environment=\"AMATERAS_HOME=/tmp/a\"\n<key>AMATERAS_HOME</key>\n<string>/tmp/b</string>";
        assert_eq!(service_definition_homes(s), ["/tmp/a", "/tmp/b"]);
        assert!(pinned_home(s).is_none());
        assert!(temp_home_in_service_definition(s).is_some());
        assert_eq!(
            service_definition_launchers(r#""C:\a.CMD" "C:\a.CMD""#),
            [r"C:\a.CMD"]
        );
    }

    #[test]
    fn account_query_is_per_unit_and_cannot_relax_ownership() {
        let home = std::env::temp_dir();
        let mut op = ServiceOperation::new(&home, 100).unwrap();
        op.note_system_unit_home("a", &home, || UnitAccount {
            user: "worker".into(),
            uid: Some(101),
            dynamic: false,
        })
        .unwrap();
        op.note_system_unit_home("a", &home, || panic!("cached"))
            .unwrap();
        assert_eq!(op.foreign_service_home_account(&home), Some("worker"));
    }
}
