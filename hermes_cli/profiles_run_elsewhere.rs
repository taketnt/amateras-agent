//! Off-host ownership markers. Presence blocks local execution even if JSON is unreadable.
use crate::utils::atomic_rename::publish_file_exclusive;
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub const RUN_ELSEWHERE_DIRNAME: &str = "profiles_run_elsewhere";

#[derive(Clone, Debug)]
pub struct RunElsewhere {
    pub profile: String,
    pub path: PathBuf,
    pub plugin: Option<String>,
    pub since: Option<String>,
}

pub fn profile_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

fn read_entry(path: PathBuf, name: &str) -> RunElsewhere {
    let data: Value = path
        .symlink_metadata()
        .ok()
        .filter(|s| s.is_file() && s.len() <= 65536)
        .and_then(|_| fs::read(&path).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let value = |k: &str| {
        data[k]
            .as_str()
            .filter(|s| !s.trim().is_empty() && !s.contains(char::is_control))
            .map(str::to_owned)
    };
    RunElsewhere {
        profile: name.into(),
        path,
        plugin: value("plugin"),
        since: value("since"),
    }
}

fn folder(root: &Path) -> io::Result<PathBuf> {
    let path = root.join(RUN_ELSEWHERE_DIRNAME);
    match path.symlink_metadata() {
        Ok(st) if st.is_dir() => Ok(path),
        Ok(_) => Err(io::ErrorKind::PermissionDenied.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(path),
        Err(e) => Err(e),
    }
}

pub fn run_elsewhere(root: &Path, profile: &str) -> io::Result<Option<RunElsewhere>> {
    if !profile_id(profile) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = folder(root)?.join(format!("{profile}.json"));
    match path.symlink_metadata() {
        Ok(_) => Ok(Some(read_entry(path, profile))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn run_elsewhere_for_home(home: &Path) -> io::Result<Option<RunElsewhere>> {
    let resolved = match home.canonicalize() {
        Ok(p) => Some(p),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    for path in std::iter::once(home).chain(resolved.as_deref()) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let (root, profile) = match path.parent() {
            Some(p) if p.ends_with("profiles") && name != "default" && profile_id(&name) => (
                p.parent().ok_or(io::ErrorKind::InvalidInput)?,
                name.as_str(),
            ),
            _ => (path, "default"),
        };
        if let Some(entry) = run_elsewhere(root, profile)? {
            return Ok(Some(entry));
        }
        let dirs = match fs::read_dir(folder(root)?) {
            Ok(dirs) => dirs,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for item in dirs {
            let marker = item?.path();
            if marker.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Some(id) = marker
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| profile_id(s))
            else {
                continue;
            };
            let candidate = if id == "default" {
                root.to_owned()
            } else {
                root.join("profiles").join(id)
            };
            match candidate.canonicalize() {
                Ok(other) if resolved.as_ref() == Some(&other) => {
                    return Ok(Some(read_entry(marker.clone(), id)))
                }
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    Ok(None)
}

pub fn home_runs_elsewhere(home: &Path) -> bool {
    !matches!(run_elsewhere_for_home(home), Ok(None))
}

pub fn require_home_runs_here(home: &Path) -> Result<(), String> {
    match run_elsewhere_for_home(home) {
        Ok(None) => Ok(()),
        Ok(Some(r)) => Err(format!(
            "profile {} runs elsewhere under {}",
            r.profile,
            r.plugin.as_deref().unwrap_or("a plugin")
        )),
        Err(_) => Err("profile marker unavailable".into()),
    }
}

pub fn without_profiles_run_elsewhere(profiles: Vec<(String, PathBuf)>) -> Vec<(String, PathBuf)> {
    profiles
        .into_iter()
        .filter(|(_, p)| !home_runs_elsewhere(p))
        .collect()
}

/// The host holds its exclusive profile lock and verifies plugin ownership.
pub fn mark_profile_run_elsewhere(
    root: &Path,
    profile: &str,
    plugin: &str,
    since: &str,
    approved: bool,
) -> io::Result<RunElsewhere> {
    let name = profile.to_ascii_lowercase();
    let plugin = plugin.trim();
    if !approved
        || !profile_id(&name)
        || plugin.is_empty()
        || plugin.contains(char::is_control)
        || plugin.len() > 256
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let dir = folder(root)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(&dir) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        result => result?,
    }
    let path = folder(root)?.join(format!("{name}.json"));
    let tmp = dir.join(format!(".{name}.{}.new", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)?;
    let written = (|| -> io::Result<bool> {
        writeln!(file, "{}", json!({"plugin":plugin,"since":since}))?;
        file.sync_all()?;
        publish_file_exclusive(&tmp, &path)
    })();
    drop(file);
    let _ = fs::remove_file(tmp);
    written?;
    let current = read_entry(path, &name);
    if current.plugin.as_deref() != Some(plugin) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(current)
}

pub fn clear_profile_run_elsewhere(
    root: &Path,
    profile: &str,
    plugin: &str,
    approved: bool,
) -> io::Result<bool> {
    if !approved || plugin.trim().is_empty() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let Some(current) = run_elsewhere(root, &profile.to_ascii_lowercase())? else {
        return Ok(false);
    };
    if current.plugin.as_deref() != Some(plugin.trim()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    fs::remove_file(current.path)?;
    Ok(true)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        plugin,
        since,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_marker_owner_can_clear() {
        let root = std::env::temp_dir().join(format!("amateras-owner-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let home = root.join("profiles/abc");
        fs::create_dir_all(&home).unwrap();
        mark_profile_run_elsewhere(&root, "ABC", "p", "now", true).unwrap();
        assert!(home_runs_elsewhere(&home));
        assert!(clear_profile_run_elsewhere(&root, "abc", "other", true).is_err());
        assert!(clear_profile_run_elsewhere(&root, "abc", "p", true).unwrap());
        assert!(!home_runs_elsewhere(&home));
        fs::remove_dir_all(root).unwrap();
    }
}
