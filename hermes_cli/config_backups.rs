//! Local, bounded snapshots of config.yaml. Backups never cause a config write.
use crate::{
    cron::jobs_time::{now_epoch, schedule_wall, utc_iso},
    utils::atomic_rename::rename_noreplace,
};
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub const DEFAULT_KEEP: usize = 5;
const LARGE_BACKUP_MIN_BYTES: u64 = 1024;

pub fn backups_dir(config: &Path) -> PathBuf {
    config
        .parent()
        .unwrap_or(Path::new("."))
        .join("backups/config")
}

fn regular(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
}

pub fn list_config_backups(config: &Path, reason: Option<&str>) -> Vec<PathBuf> {
    let root = backups_dir(config);
    if root.is_symlink() || root.parent().is_some_and(Path::is_symlink) {
        return Vec::new();
    }
    let Ok(entries) = root.read_dir() else {
        return Vec::new();
    };
    let Some(name) = config.file_name().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let prefix = match reason.filter(|s| !s.is_empty()) {
        Some(tag) => format!("{name}.{tag}."),
        None => format!("{name}."),
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .map(|e| e.path())
        .filter(|p| regular(p))
        .collect();
    paths.sort_unstable_by(|a, b| b.cmp(a));
    paths
}

fn legacy(name: &str) -> bool {
    name.strip_prefix("config.yaml.bak.")
        .is_some_and(|s| s.as_bytes().first().is_some_and(u8::is_ascii_digit))
        || name.starts_with("config.yaml.corrupt.") && name.ends_with(".bak")
        || name.starts_with("config.yaml.bak-pre-migrate-")
}

fn secure(path: &Path, keep_group: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = path.symlink_metadata()?;
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular backup",
            ));
        }
        let mode = if keep_group {
            meta.permissions().mode() & 0o770
        } else {
            0o600
        };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (path, keep_group);
    Ok(())
}

fn sweep_legacy_siblings(config: &Path, root: &Path) {
    let Some(parent) = config.parent() else {
        return;
    };
    let Ok(files) = parent.read_dir() else {
        return;
    };
    for entry in files.flatten() {
        let name = entry.file_name();
        if legacy(&name.to_string_lossy()) && regular(&entry.path()) {
            let dest = root.join(name);
            if rename_noreplace(&entry.path(), &dest).unwrap_or(false) {
                let _ = secure(&dest, false);
            }
        }
    }
}

fn size(path: &Path) -> u64 {
    path.symlink_metadata()
        .ok()
        .filter(|m| m.is_file())
        .map_or(0, |m| m.len())
}

fn prune_backups(backups: &[PathBuf], reason: &str, keep: usize) -> io::Result<()> {
    let (kept, stale) = backups.split_at(keep.min(backups.len()));
    let spare = if reason == "good" && !kept.is_empty() {
        let largest = kept.iter().map(|p| size(p)).max().unwrap_or(0);
        let threshold = LARGE_BACKUP_MIN_BYTES.max(largest.saturating_mul(2));
        stale
            .iter()
            .filter(|p| size(p) >= threshold)
            .max_by_key(|p| (size(p), p.file_name().map(|s| s.to_owned())))
    } else {
        None
    };
    for path in stale {
        if Some(path) != spare && regular(path) {
            match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                other => other?,
            }
        }
    }
    Ok(())
}

fn write_exclusive(dest: &Path, bytes: &[u8]) -> io::Result<bool> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let temp = dest.with_file_name(format!(".config-{}-{serial}.tmp", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        rename_noreplace(&temp, dest)
    })();
    if !matches!(result, Ok(true)) {
        let _ = fs::remove_file(temp);
    }
    result
}

/// Save the exact bytes validated under the writer lock.
pub(super) fn save_snapshot(config: &Path, bytes: &[u8], reason: &str) -> io::Result<PathBuf> {
    let root = backups_dir(config);
    if root.is_symlink() || root.parent().is_some_and(Path::is_symlink) {
        return Err(io::Error::other("unsafe config backup directory"));
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(&root)?;
    let now = now_epoch();
    let iso = utc_iso(schedule_wall(now, None).unwrap_or(now));
    let stamp = iso[..19].replace(['-', ':'], "").replace('T', "-");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let dest = root.join(format!("config.yaml.{reason}.{stamp}.{nanos:020}"));
    if !write_exclusive(&dest, bytes)? {
        return Err(io::Error::other("backup collision"));
    }
    let mut existing = list_config_backups(config, Some(reason));
    existing.retain(|p| p != &dest);
    existing.insert(0, dest.clone());
    prune_backups(&existing, reason, DEFAULT_KEEP)?;
    Ok(dest)
}

fn backup_at(config: &Path, reason: &str, keep: usize, stamp: &str) -> io::Result<Option<PathBuf>> {
    if reason.is_empty()
        || !reason
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        || size(config) == 0
    {
        return Ok(None);
    }
    let root = backups_dir(config);
    if root.is_symlink() || root.parent().is_some_and(Path::is_symlink) {
        return Ok(None);
    }
    let mut dir = fs::DirBuilder::new();
    dir.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.create(&root)?;
    sweep_legacy_siblings(config, &root);
    for path in list_config_backups(config, None) {
        secure(&path, true)?;
    }
    let mut existing = list_config_backups(config, Some(reason));
    let data = fs::read(config)?;
    if data.is_empty() {
        return Ok(None);
    }
    if let Some(newest) = existing.first() {
        if data == fs::read(newest)? {
            return Ok(None);
        }
    }
    let Some(name) = config.file_name().and_then(|s| s.to_str()) else {
        return Ok(None);
    };
    let dest = root.join(format!("{name}.{reason}.{stamp}"));
    if !write_exclusive(&dest, &data)? {
        return Ok(None);
    }
    existing.insert(0, dest.clone());
    prune_backups(&existing, reason, keep)?;
    Ok(Some(dest))
}

pub fn backup_config(config: &Path, reason: &str, keep: usize) -> Option<PathBuf> {
    let now = now_epoch();
    let iso = utc_iso(schedule_wall(now, None).unwrap_or(now));
    let stamp = iso.get(..19)?.replace(['-', ':'], "").replace('T', "-");
    backup_at(config, reason, keep, &stamp).ok().flatten()
}

pub fn backup_before_shrink(config: &Path, existing: &Value, proposed: &Value) -> Option<PathBuf> {
    let old = existing.as_object()?;
    let new = proposed.as_object()?;
    if old.is_empty() || size(config) < LARGE_BACKUP_MIN_BYTES {
        return None;
    }
    let dropped: Vec<_> = old.keys().filter(|k| !new.contains_key(*k)).collect();
    if dropped.len() * 2 >= old.len()
        || dropped
            .iter()
            .any(|k| matches!(k.as_str(), "model" | "plugins" | "delegation"))
    {
        return backup_config(config, "pre-shrink", DEFAULT_KEEP);
    }
    None
}

pub fn load_newest_good_backup(
    config: &Path,
    parse: impl FnOnce(&str) -> Result<Value, String>,
) -> Option<Value> {
    let file = list_config_backups(config, Some("good"))
        .into_iter()
        .next()?;
    let bytes = super::config_backend::snapshot(&file).ok()??;
    let text = std::str::from_utf8(&bytes).ok()?;
    parse(text.trim_start_matches('\u{feff}'))
        .ok()
        .filter(Value::is_object)
}

pub const ORDERED_LEGACY_SIBLING_GLOBS: &[&str] = &[
    "config.yaml.bak.[0-9]*",
    "config.yaml.corrupt.*.bak",
    "config.yaml.bak-pre-migrate-*",
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn duplicate_rotation_shrink_and_bad_newest() -> io::Result<()> {
        let home = std::env::temp_dir().join(format!("amateras-backup-{}", std::process::id()));
        fs::create_dir(&home)?;
        let file = home.join("config.yaml");
        let legacy = home.join("config.yaml.bak.20200101");
        let note = home.join("config.yaml.bak-my-note");
        fs::write(&legacy, "old")?;
        fs::write(&note, "mine")?;
        let data = json!({"model":"x".repeat(2048),"a":1,"b":2});
        fs::write(&file, data.to_string())?;
        assert!(backup_before_shrink(&file, &data, &json!({"a":1,"b":2})).is_some());
        assert!(!legacy.exists() && note.exists());
        let original = backup_at(&file, "good", 1, "20250201-120000")?.unwrap();
        assert!(backup_at(&file, "good", 1, "20250201-120001")?.is_none());
        for (i, value) in ["{}", "[]"].iter().enumerate() {
            fs::write(&file, value)?;
            backup_at(&file, "good", 1, &format!("20250201-12001{i}"))?;
        }
        assert_eq!(list_config_backups(&file, Some("good")).len(), 2);
        assert!(original.is_file());
        assert!(load_newest_good_backup(&file, |s| serde_json::from_str(s)
            .map_err(|e| e.to_string()))
        .is_none());
        assert!(backup_config(&file, "../escape", 5).is_none());
        fs::remove_dir_all(home)
    }
}
