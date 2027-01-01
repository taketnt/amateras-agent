//! Resolve a restart target without copying the supervisor environment.
use super::gateway_runtime_start::strip_supervisor_markers;
use crate::terminal_backends::terminal_scope::Variables;
use std::path::{Component, Path};

fn profile(argv: &[String]) -> Result<Option<&str>, &'static str> {
    let mut found = None;
    let mut iter = argv.iter();
    while let Some(part) = iter.next() {
        let raw = match part.as_str() {
            "--profile" | "-p" => iter.next().ok_or("missing profile")?.as_str(),
            s => match s.strip_prefix("--profile=") {
                Some(name) => name,
                None => continue,
            },
        };
        if raw.is_empty()
            || raw.starts_with(['.', '-'])
            || raw.contains(['/', '\\'])
            || raw.chars().any(char::is_control)
            || found.is_some_and(|old| old != raw)
        {
            return Err("invalid or conflicting gateway profile");
        }
        found = Some(raw);
    }
    Ok(found)
}

pub fn pin_host_profile_selector(argv: &[String]) -> Result<Vec<String>, &'static str> {
    let mut next = argv.to_vec();
    if profile(argv)?.is_none() {
        if let Some(i) = argv.iter().position(|s| s == "gateway") {
            next.splice(i..i, ["--profile".into(), "default".into()]);
        }
    }
    Ok(next)
}

pub fn settle_host_respawn(
    argv: &[String],
    live_host_owner: bool,
    home: &Path,
    default: &Path,
) -> Result<(Vec<String>, bool), &'static str> {
    let is_host = argv.iter().any(|s| s == "gateway")
        && match profile(argv)? {
            Some(name) => name == "default",
            None => live_host_owner || (home.is_absolute() && home == default),
        };
    Ok((
        if is_host {
            pin_host_profile_selector(argv)?
        } else {
            argv.to_vec()
        },
        is_host,
    ))
}

/// Only non-secret launcher settings are accepted from the verified host.
pub fn restart_watcher_env(home: &Path, approved: &Variables) -> Result<Variables, &'static str> {
    if !home.is_absolute()
        || home.parent().is_none()
        || home.components().any(|c| c == Component::ParentDir)
    {
        return Err("invalid gateway home");
    }
    let mut env = Variables::new();
    for name in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "SYSTEMROOT",
        "LANG",
        "LC_ALL",
        "TZ",
        "TERM",
        "TMPDIR",
        "TEMP",
        "TMP",
    ] {
        if let Some(value) = approved.get(name).filter(|v| !v.contains('\0')) {
            env.insert(name.into(), value.clone());
        }
    }
    env.insert(
        "AMATERAS_HOME".into(),
        home.to_str().ok_or("invalid home encoding")?.into(),
    );
    strip_supervisor_markers(&mut env);
    Ok(env)
}

crate::native::inputs::selectors! {
    @module membership;
    Argv {
        gateway ["gateway"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_profile_wins_and_ambiguous_target_is_refused() {
        let root = std::env::temp_dir();
        let argv = ["amateras", "gateway", "run"].map(String::from);
        let pinned = settle_host_respawn(&argv, true, &root, &root).unwrap().0;
        assert_eq!(&pinned[1..3], ["--profile", "default"]);
        let named = ["-p", "work", "gateway"].map(String::from);
        assert!(!settle_host_respawn(&named, true, &root, &root).unwrap().1);
        assert!(
            pin_host_profile_selector(&["-p".into(), "a".into(), "--profile=b".into()]).is_err()
        );
    }

    #[test]
    fn restart_does_not_forward_profile_secrets() {
        let vars = Variables::from([
            ("SLACK_BOT_TOKEN".into(), "private".into()),
            ("INVOCATION_ID".into(), "stale".into()),
        ]);
        let home = std::env::temp_dir().join("amateras-profile");
        let env = restart_watcher_env(&home, &vars).unwrap();
        assert_eq!(env.len(), 1);
        assert_eq!(env["AMATERAS_HOME"], home.to_str().unwrap());
    }
}
