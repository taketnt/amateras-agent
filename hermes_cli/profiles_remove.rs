//! Finish an explicitly authorized, tombstoned named-profile deletion.
use crate::gateway::runtime_ownership::{exclusive_maintenance, LockProvider};
use serde_json::json;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

pub const OWNER_RELEASE_WAIT_SECONDS: u64 = 60;

fn named(name: &str) -> bool {
    !name.eq_ignore_ascii_case("default")
        && name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

fn marker(profile: &Path) -> Option<PathBuf> {
    let dir = profile.parent()?;
    let name = profile.file_name()?.to_str()?;
    if !named(name) || !dir.ends_with("profiles") || dir.is_symlink() {
        return None;
    }
    let deleted = dir.join(".deleted");
    (!deleted.is_symlink()).then(|| deleted.join(name))
}

fn incomplete(profile: &Path) -> bool {
    let Some(path) = marker(profile) else {
        return false;
    };
    if !profile.is_dir() || profile.is_symlink() || !path.try_exists().unwrap_or(true) {
        return false;
    }
    path.is_symlink()
        || [
            "config.yaml",
            ".env",
            "SOUL.md",
            "profile.yaml",
            "auth.json",
            "state.db",
        ]
        .iter()
        .any(|name| {
            let file = profile.join(name);
            file.is_file() || file.is_symlink()
        })
        || !fs::read_to_string(path).is_ok_and(|s| s.trim() == "deleted")
}

pub fn delete_incomplete_message(canon: &str, dir: &Path) -> Option<String> {
    incomplete(dir).then(|| {
        format!(
            "Deletion of profile '{canon}' did not finish. {} still holds its files. Keep it with \
         'amateras profile rename {canon} <new-name>' or finish deleting it with \
         'amateras profile delete {canon}'.",
            dir.display()
        )
    })
}

pub fn unfinished_deletes(home: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let dir = home.join("profiles");
    if dir.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if !dir.try_exists()? {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        let profile = item.path();
        if incomplete(&profile) {
            entries.push((item.file_name().to_string_lossy().into_owned(), profile));
        }
    }
    entries.sort();
    Ok(entries)
}

pub fn delete_failed_error(canon: &str, dir: &Path, error: &io::Error) -> String {
    let hint = delete_incomplete_message(canon, dir).unwrap_or_default();
    format!(
        "Could not remove profile directory {}: {error}. {hint}",
        dir.display()
    )
}

fn record_delete_finished(path: &Path) -> io::Result<()> {
    if path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    match fs::OpenOptions::new().write(true).open(path) {
        Ok(mut f) => {
            let meta = f.metadata()?;
            if !meta.is_file() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            #[cfg(unix)]
            if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            f.set_len(0)?;
            f.write_all(b"deleted\n")?;
            f.sync_all()
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn with_unowned<T>(
    locks: &impl LockProvider,
    profile: &Path,
    timeout: Duration,
    work: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let start = Instant::now();
    let mut action = Some(work);
    loop {
        let result = exclusive_maintenance(
            locks,
            &[profile.to_owned()],
            &json!({"pid":std::process::id()}),
            "profile deletion",
            |_| (action.take().ok_or(io::ErrorKind::Interrupted)?)(),
        );
        match result {
            Err(e) if action.is_some() && e.kind() == io::ErrorKind::WouldBlock => {
                let left = timeout.saturating_sub(start.elapsed());
                if left.is_zero() {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                thread::sleep(left.min(Duration::from_millis(250)));
            }
            other => return other,
        }
    }
}

pub fn wait_profile_unowned(locks: &impl LockProvider, dir: &Path, timeout: Duration) -> bool {
    with_unowned(locks, dir, timeout, || Ok(())).is_ok()
}

/// The caller holds a profile namespace lease across authorization and completion.
/// The host removes only the specified tree without following links. On a retry
/// it may repair owner-write permissions inside that tree only.
pub trait RemovalHost: LockProvider {
    fn approve_delete(&self, profile: &Path) -> bool;
    fn release_held_by_this_process(&self, profile: &Path);
    fn remove_tree(&self, profile: &Path, repair_permissions: bool) -> io::Result<()>;
}

pub fn finish_delete(host: &impl RemovalHost, home: &Path, canon: &str) -> io::Result<()> {
    if !named(canon) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let profile = home.canonicalize()?.join("profiles").join(canon);
    let tombstone = marker(&profile).ok_or(io::ErrorKind::PermissionDenied)?;
    if !incomplete(&profile)
        || tombstone.is_symlink()
        || !tombstone.is_file()
        || !host.approve_delete(&profile)
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    host.release_held_by_this_process(&profile);
    with_unowned(
        host,
        &profile,
        Duration::from_secs(OWNER_RELEASE_WAIT_SECONDS),
        || {
            let mut repair = false;
            for attempt in 0..3 {
                if profile.is_symlink()
                    || marker(&profile).as_ref() != Some(&tombstone)
                    || !tombstone.is_file()
                    || tombstone.is_symlink()
                {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                let result = host.remove_tree(&profile, repair);
                if !profile.try_exists()? && !profile.is_symlink() {
                    return record_delete_finished(&tombstone);
                }
                let error = result
                    .err()
                    .unwrap_or_else(|| io::Error::other("profile still present"));
                if attempt == 2 {
                    return Err(error);
                }
                repair = error.kind() == io::ErrorKind::PermissionDenied;
                thread::sleep(Duration::from_millis(300 * (attempt + 1)));
            }
            Err(io::ErrorKind::TimedOut.into())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletion_only_accepts_named_profiles() {
        for n in ["default", "DEFAULT", "..", "a/b", ".deleted", ""] {
            assert!(!named(n));
        }
        assert!(named("work-1"));
    }

    #[test]
    fn completed_marker_does_not_hide_remaining_identity_files() {
        let root = std::env::temp_dir().join(format!("amateras-delete-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let p = root.join("profiles/demo");
        fs::create_dir_all(&p).unwrap();
        let t = marker(&p).unwrap();
        fs::create_dir(t.parent().unwrap()).unwrap();
        record_delete_finished(&t).unwrap();
        assert!(!t.exists());
        fs::write(&t, "incomplete").unwrap();
        assert_eq!(unfinished_deletes(&root).unwrap().len(), 1);
        record_delete_finished(&t).unwrap();
        assert!(!incomplete(&p));
        fs::write(p.join("config.yaml"), "").unwrap();
        assert!(incomplete(&p));
        fs::remove_dir_all(root).unwrap();
    }
}
