//! Resolve local launch metadata only. No process creation or inherited credentials.
use crate::{
    amateras_platform::resolver::{
        core::{locate_command, LookupContext},
        known_dirs::user_local_bin,
    },
    providers::{ExternalProcess, Registry},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub fn external_process_command<'a>(
    spec: &'a ExternalProcess,
    overrides: &'a BTreeMap<String, String>,
) -> &'a str {
    spec.command_env_vars
        .iter()
        .filter_map(|name| overrides.get(name))
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .unwrap_or(&spec.command)
}

pub fn resolve_external_process_command(
    command: &str,
    ctx: &LookupContext,
    trusted: &impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if command.trim().is_empty() || command.chars().any(char::is_control) {
        return None;
    }
    let found = locate_command(command, ctx, user_local_bin(std::env::consts::OS));
    let path = Path::new(found.command()?);
    if !path.is_absolute() {
        return None;
    }
    let path = path.canonicalize().ok()?;
    trusted(&path).then_some(path)
}

/// Return the chosen path and whether a stale local override fell back to the
/// same provider's verified default. The result never authorizes execution.
pub fn external_process_command_and_path(
    provider: &str,
    spec: &ExternalProcess,
    overrides: &BTreeMap<String, String>,
    ctx: &LookupContext,
    trusted: impl Fn(&Path) -> bool,
) -> Option<(PathBuf, bool)> {
    if !matches!(
        provider,
        "anthropic" | "openai-codex" | crate::directsdk::ID
    ) || spec.validate().is_err()
    {
        return None;
    }
    let command = external_process_command(spec, overrides);
    if let Some(path) = resolve_external_process_command(command, ctx, &trusted) {
        return Some((path, false));
    }
    if command == spec.command {
        return None;
    }
    resolve_external_process_command(&spec.command, ctx, &trusted).map(|path| (path, true))
}

pub fn missing_command_message(spec: &ExternalProcess, stale: bool) -> String {
    let mut msg =
        String::from("Amateras could not find a verified provider command. Install the CLI");
    if let Some(name) = spec
        .command_env_vars
        .first()
        .filter(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
    {
        if stale {
            msg.push_str(&format!(" or correct {name} in the active profile's .env"));
        } else {
            msg.push_str(&format!(" or set {name} to its full path"));
        }
    }
    msg.push_str(", then try again.");
    msg
}

pub fn external_process_launch_env_names(registry: &Registry) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    for p in registry.list_providers() {
        let row = p.as_mapping();
        if row["auth_type"] != "external_process" {
            continue;
        }
        for name in p
            .strings("process_command_env_vars")
            .chain(row["process_args_env_var"].as_str())
        {
            if !name.is_empty() {
                result.insert(name.to_ascii_uppercase());
            }
        }
    }
    result
}

pub fn env_writer_launch_denylist(registry: &Registry, legacy: &[String]) -> BTreeSet<String> {
    let mut names = external_process_launch_env_names(registry);
    names.extend(
        legacy
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_uppercase()),
    );
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_override_is_never_echoed() {
        let spec = ExternalProcess {
            command: "claude".into(),
            command_env_vars: vec!["COMMAND_A".into(), "COMMAND_B".into()],
            ..Default::default()
        };
        let vars = BTreeMap::from([
            ("COMMAND_A".into(), " ".into()),
            ("COMMAND_B".into(), " private/path ".into()),
        ]);
        assert_eq!(external_process_command(&spec, &vars), "private/path");
        assert!(!missing_command_message(&spec, true).contains("private/path"));
        assert!(
            env_writer_launch_denylist(&Registry::new(), &["legacy_cmd".into()])
                .contains("LEGACY_CMD")
        );
    }
}
