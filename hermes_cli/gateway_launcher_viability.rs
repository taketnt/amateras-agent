//! Read-only service launcher checks under the intended service account.
use super::runtime_paths::{runtime_facts_path, site_packages, RuntimePaths};
use std::path::{Path, PathBuf};

pub const STORE_LAUNCHER_SUFFIX: &str = "/.amateras/bin/amateras";

#[derive(Debug, PartialEq)]
pub struct Scope {
    pub root: PathBuf,
    pub home: PathBuf,
    pub owner: Option<(u32, String)>,
}

pub struct SystemUser {
    pub username: String,
    pub uid: u32,
    pub user_home: PathBuf,
    pub profile_home: PathBuf,
}

pub fn service_launcher_scope(
    root: &Path,
    home: &Path,
    caller_home: &Path,
    system_user: Option<&SystemUser>,
) -> Scope {
    match system_user {
        None => Scope {
            root: root.to_owned(),
            home: home.to_owned(),
            owner: None,
        },
        Some(user) => Scope {
            root: root
                .strip_prefix(caller_home)
                .map(|tail| user.user_home.join(tail))
                .unwrap_or_else(|_| root.to_owned()),
            home: user.profile_home.clone(),
            owner: Some((user.uid, user.username.clone())),
        },
    }
}

pub enum Activation<'a> {
    Native,
    Missing,
    Unreadable {
        permission_denied: bool,
        named_install: bool,
        public_reason: String,
    },
    Committed(&'a RuntimePaths),
}

pub fn launcher_activation_failure(state: Activation<'_>) -> Option<String> {
    match state {
        Activation::Native => None,
        Activation::Missing => {
            Some("no dependency environment is committed for this install".into())
        }
        Activation::Unreadable {
            permission_denied: true,
            named_install: true,
            ..
        } => None,
        Activation::Unreadable { public_reason, .. } => Some(public_reason),
        Activation::Committed(paths) => {
            let selected = site_packages(paths);
            if selected.iter().any(|dir| dir.is_dir()) || !runtime_facts_path(paths).is_file() {
                return None;
            }
            let path = selected
                .first()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            Some(format!(
                "dependency environment has no site-packages: {path}"
            ))
        }
    }
}

pub fn definition_launcher_failure<'a>(
    definition: &str,
    scope: &Scope,
    observe: impl FnOnce(&Scope) -> Activation<'a>,
) -> Option<(PathBuf, String)> {
    if !definition.contains(STORE_LAUNCHER_SUFFIX) {
        return None;
    }
    launcher_activation_failure(observe(scope)).map(|reason| (scope.root.clone(), reason))
}

pub fn refuse_unbootable_launcher_write<'a>(
    definition: &str,
    kind: &str,
    scope: &Scope,
    observe: impl FnOnce(&Scope) -> Activation<'a>,
    mut report: impl FnMut(&str),
) -> bool {
    let Some((root, reason)) = definition_launcher_failure(definition, scope, observe) else {
        return false;
    };
    let launcher = root.join(".amateras/bin/amateras");
    report(&format!(
        "✗ Not writing the gateway {kind}. Launcher {} would exit at start ({reason}).",
        launcher.display()
    ));
    report("  The installed service definition, if any, is left unchanged.");
    report("  Repair the installation or retry with the launcher already used by this service.");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_user_and_launcher_only() {
        let user = SystemUser {
            username: "service".into(),
            uid: 42,
            user_home: "other".into(),
            profile_home: "other/.amateras".into(),
        };
        let scope = service_launcher_scope(
            Path::new("me/project"),
            Path::new("me/.amateras"),
            Path::new("me"),
            Some(&user),
        );
        assert_eq!(scope.root, Path::new("other/project"));
        assert!(definition_launcher_failure("native", &scope, |_| panic!()).is_none());
        let mut lines = Vec::new();
        assert!(refuse_unbootable_launcher_write(
            STORE_LAUNCHER_SUFFIX,
            "unit",
            &scope,
            |_| Activation::Missing,
            |line| lines.push(line.to_owned()),
        ));
        assert_eq!(lines.len(), 3);
        assert!(launcher_activation_failure(Activation::Unreadable {
            named_install: true,
            permission_denied: true,
            public_reason: "permission".into(),
        })
        .is_none());
    }
}
