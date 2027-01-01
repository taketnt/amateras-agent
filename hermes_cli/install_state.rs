//! Detect local use from bounded, host-selected roots. No trial or login handling.
use serde_json::Value;
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const MAX_FILE_BYTES: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    MachineMarker,
    OnboardingDone,
    NamedProfile,
    ProviderConfig,
    Messages,
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub evidence: Evidence,
    pub path: PathBuf,
}

#[derive(Default)]
pub struct InstallState {
    pub findings: Vec<Finding>,
}

impl InstallState {
    pub fn existing(&self) -> bool {
        !self.findings.is_empty()
    }
    pub fn fresh(&self) -> bool {
        self.findings.is_empty()
    }
}

pub fn config_evidence(config: &Value, named_profile: bool) -> Option<Evidence> {
    if config["onboarding"]["run"] == false {
        Some(Evidence::OnboardingDone)
    } else if named_profile {
        Some(Evidence::NamedProfile)
    } else if config["model"]["provider"]
        .as_str()
        .is_some_and(|s| !matches!(s.trim(), "" | "auto"))
    {
        Some(Evidence::ProviderConfig)
    } else {
        None
    }
}

fn local_config(root: &Path) -> io::Result<Value> {
    let path = root.join("config.yaml");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Value::Null),
        Err(e) => return Err(e),
        Ok(meta) if !meta.is_file() || meta.len() > MAX_FILE_BYTES => {
            return Err(io::ErrorKind::InvalidData.into())
        }
        _ => {}
    }
    let mut text = String::new();
    fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Ok(Value::Null);
    }
    let data: Value = serde_json::from_str(text)?;
    if !data.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(data)
}

/// The host supplies canonical protected directories, active profile detection and
/// a read-only message probe. Ambiguous observations never qualify as fresh.
pub fn probe(
    markers: &[PathBuf],
    roots: &[PathBuf],
    protected: &[PathBuf],
    named: impl Fn(&Path) -> io::Result<bool>,
    messages: impl Fn(&Path) -> io::Result<bool>,
) -> InstallState {
    let found = |evidence, path: &Path| InstallState {
        findings: vec![Finding {
            evidence,
            path: path.to_owned(),
        }],
    };
    for path in markers {
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_file() => return found(Evidence::MachineMarker, path),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            _ => return found(Evidence::Unreadable, path),
        }
    }
    for path in roots {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Ok(m) if m.is_dir() => {}
            _ => return found(Evidence::Unreadable, path),
        }
        let check = || -> io::Result<Option<Evidence>> {
            let root = path.canonicalize()?;
            if protected.iter().any(|p| root.starts_with(p)) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let config = local_config(&root)?;
            if config["onboarding"]["run"] == false {
                return Ok(Some(Evidence::OnboardingDone));
            }
            if let Some(reason) = config_evidence(&config, named(&root)?) {
                return Ok(Some(reason));
            }
            let db = root.join("state.db");
            match fs::symlink_metadata(&db) {
                Ok(m) if m.is_file() => Ok(messages(&db)?.then_some(Evidence::Messages)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                _ => Err(io::ErrorKind::PermissionDenied.into()),
            }
        };
        match check() {
            Ok(Some(reason)) => return found(reason, path),
            Err(_) => return found(Evidence::Unreadable, path),
            Ok(None) => {}
        }
    }
    InstallState::default()
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_SHARED_AUTH_DIR",
        InputType::Text,
        None,
    )]
};

pub fn matches_user_env_categories(value: &str) -> bool {
    matches!(value, "provider" | "tool" | "messaging" | "skill")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Model {
        provider,
    }
    Row {
        source => "",
    }
}

pub const CLAIM_LOCK_TIMEOUT_SECONDS: f64 = 30.0;
pub const DB_BUSY_SECONDS: f64 = 1.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        run,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Store {
        active_provider,
        providers,
    }
}

crate::native::inputs::checks! {
    Section {
        run_is_false ["run"] eq => false,
    }
    Store {
        has_active_provider ["active_provider"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn named_profile_precedes_provider() {
        let v = json!({"model":{"provider":"anthropic"}});
        assert_eq!(config_evidence(&v, true), Some(Evidence::NamedProfile));
        assert_eq!(config_evidence(&v, false), Some(Evidence::ProviderConfig));
        assert_eq!(
            config_evidence(&json!({"model":{"provider":"auto"}}), false),
            None
        );
    }

    #[test]
    fn protected_home_does_not_trigger_probes() {
        let root = std::env::temp_dir().canonicalize().unwrap();
        let paths = std::slice::from_ref(&root);
        let state = probe(&[], paths, paths, |_| panic!(), |_| panic!());
        assert!(state.existing());
        assert_eq!(state.findings[0].evidence, Evidence::Unreadable);
    }
}
