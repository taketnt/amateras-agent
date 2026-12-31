//! Process-level Amateras paths. The source filename tracks the upstream tree.
use std::{env, fs, path::PathBuf};

fn user_home() -> Result<PathBuf, String> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| format!("set AMATERAS_HOME or {key}"))
}

pub fn get_amateras_home() -> Result<PathBuf, String> {
    let raw = env::var("AMATERAS_HOME").or_else(|e| match e {
        env::VarError::NotPresent => Ok(String::new()),
        _ => Err("invalid AMATERAS_HOME encoding"),
    })?;
    let value = raw.trim();
    if value.is_empty() {
        return Ok(user_home()?.join(".amateras"));
    }
    let path = PathBuf::from(value);
    if let Ok(rest) = path.strip_prefix("~") {
        return Ok(user_home()?.join(rest));
    }
    Ok(path)
}

pub fn state_db(create: bool) -> Result<PathBuf, String> {
    let home = get_amateras_home()?;
    if create {
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&home).map_err(|e| e.to_string())?;
    }
    if !home.symlink_metadata().map_err(|e| e.to_string())?.is_dir() {
        return Err("expected a local Amateras directory".into());
    }
    Ok(home.join("state.db"))
}

/// SQLite's NOFOLLOW rejects a symlink anywhere in the path, including system
/// ones such as macOS `/var`. Resolve the directory only, so that a database
/// file which is itself a symlink is still refused.
pub(crate) fn resolve_parent(path: &std::path::Path) -> Result<PathBuf, String> {
    let name = path.file_name().ok_or("database path has no file name")?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    Ok(fs::canonicalize(parent)
        .map_err(|e| e.to_string())?
        .join(name))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_CONTAINER", InputType::Text, None),
        Input::new("AMATERAS_DATA_DIR_SUFFIX", InputType::Text, None),
        Input::new("AMATERAS_GID", InputType::Integer, None),
        Input::new("AMATERAS_HOME", InputType::Text, None),
        Input::new("AMATERAS_HOME_MODE", InputType::Text, None),
        Input::new("AMATERAS_MANAGED", InputType::Text, None),
        Input::new("AMATERAS_SKIP_CHMOD", InputType::Text, None),
        Input::new("AMATERAS_UID", InputType::Integer, None),
        Input::new("LOCALAPPDATA", InputType::Text, None),
        Input::new("PATH", InputType::Text, None),
        Input::new("SUDO_USER", InputType::Text, None),
    ]
};
