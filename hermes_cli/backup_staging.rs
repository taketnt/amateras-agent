//! Backup staging owned by a kernel lease. A name, PID or timestamp alone never proves ownership.
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

const PREFIX: &str = ".amateras-backup-stage-";
const LEASE: &str = "owner.lock";
const PAYLOADS: [&str; 5] = [
    "archive.partial",
    "snapshot.db",
    "snapshot.db-journal",
    "snapshot.db-wal",
    "snapshot.db-shm",
];
static ACTIVE: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

/// The local host must take a nonblocking exclusive kernel lock on this file
/// (byte zero on Windows) held until it is closed. An error never permits reclaim.
pub type LeaseLock<'a> = &'a dyn Fn(&File) -> io::Result<()>;

fn plain(path: &Path, directory: bool) -> bool {
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    if directory {
        return meta.is_dir();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return false;
        }
    }
    meta.is_file()
}

fn stage_name(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    let id = name.strip_prefix(PREFIX)?;
    (id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    .then_some(name)
}

fn marker(name: &str) -> String {
    format!("amateras-backup-stage-v1:{name}\n")
}

fn entries(stage: &Path) -> Option<Vec<PathBuf>> {
    if !plain(stage, true) {
        return None;
    }
    let mut files = Vec::new();
    for item in fs::read_dir(stage).ok()? {
        let path = item.ok()?.path();
        let name = path.file_name()?.to_str()?;
        if !(name == LEASE || PAYLOADS.contains(&name)) || !plain(&path, false) {
            return None;
        }
        files.push(path);
    }
    Some(files)
}

fn marked(stage: &Path) -> Option<bool> {
    let name = stage_name(stage)?;
    entries(stage)?;
    let path = stage.join(LEASE);
    if !plain(&path, false) {
        return None;
    }
    let mut lease = File::open(path).ok()?;
    lease.seek(SeekFrom::Start(1)).ok()?;
    let mut data = Vec::new();
    lease.take(128).read_to_end(&mut data).ok()?;
    Some(data == marker(name).as_bytes())
}

pub fn is_backup_staging(stage: &Path) -> bool {
    marked(stage) == Some(true)
}

fn remove_payload(stage: &Path) -> io::Result<()> {
    let paths =
        entries(stage).ok_or_else(|| io::Error::other("unexpected backup staging contents"))?;
    for path in paths {
        if path.file_name().is_some_and(|name| name != LEASE) {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn remove_shell(stage: &Path) -> io::Result<()> {
    fs::remove_file(stage.join(LEASE))?;
    fs::remove_dir(stage)
}

fn active(stage: &Path) -> bool {
    ACTIVE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(stage)
}

fn reclaim_one(stage: &Path, lock: LeaseLock<'_>) -> bool {
    if active(stage) || !is_backup_staging(stage) {
        return false;
    }
    let Ok(lease) = OpenOptions::new()
        .read(true)
        .write(true)
        .open(stage.join(LEASE))
    else {
        return false;
    };
    if lock(&lease).is_err() || !is_backup_staging(stage) || remove_payload(stage).is_err() {
        return false;
    }
    drop(lease);
    remove_shell(stage).is_ok()
}

fn children(directory: &Path) -> Vec<PathBuf> {
    if !plain(directory, true) {
        return Vec::new();
    }
    let mut paths: Vec<_> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    paths.sort();
    paths
}

pub fn reclaim_backup_staging(directory: &Path, lock: LeaseLock<'_>) {
    for path in children(directory) {
        if stage_name(&path).is_some() {
            reclaim_one(&path, lock);
        }
    }
}

fn legacy(name: &str) -> bool {
    if name
        .strip_prefix("tmp")
        .and_then(|s| s.strip_suffix(".db"))
        .is_some_and(|s| !s.is_empty())
    {
        return true;
    }
    let Some((stem, suffix)) = name
        .strip_prefix('.')
        .and_then(|s| s.strip_suffix(".partial"))
        .and_then(|s| s.rsplit_once(".zip."))
    else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    !stem.is_empty()
        && suffix
            .split_once('-')
            .is_some_and(|(a, b)| digits(a) && digits(b))
}

#[derive(Default)]
pub struct Residue {
    named: Vec<PathBuf>,
}

impl Residue {
    fn note(&mut self, path: &Path) {
        if !self.named.iter().any(|p| p == path) {
            self.named.push(path.to_owned());
        }
    }

    pub fn warn_legacy_backup_file(&mut self, path: &Path) {
        if path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(legacy)
        {
            self.note(path);
        }
    }

    pub fn print_backup_residue(&self, result: bool, mut echo: impl FnMut(&str)) -> bool {
        if !self.named.is_empty() {
            echo("Possible leftovers from an interrupted backup. Inspect before removing.");
            for path in &self.named {
                echo(&format!("    {}", path.display()));
            }
        }
        result
    }

    pub fn prune_backup_staging(
        &mut self,
        directory: &Path,
        names: &[String],
        lock: LeaseLock<'_>,
    ) -> Vec<String> {
        let mut kept = Vec::new();
        for name in names {
            let stage = directory.join(name);
            if Path::new(name).file_name() != Some(name.as_ref()) {
                kept.push(name.clone());
                continue;
            }
            match marked(&stage) {
                Some(true) => {
                    reclaim_one(&stage, lock);
                }
                Some(false) if !active(&stage) => self.note(&stage),
                Some(false) => (),
                None => kept.push(name.clone()),
            }
        }
        kept
    }
}

pub fn sweep_backup_folders(
    root: &Path,
    output: &Path,
    backups_dir: &str,
    lock: LeaseLock<'_>,
) -> Residue {
    let mut folders = vec![root.join(backups_dir), output.to_owned()];
    for profile in children(&root.join("profiles")) {
        if plain(&profile, true) {
            folders.push(profile.join(backups_dir));
        }
    }
    let mut seen = HashSet::new();
    let mut residue = Residue::default();
    for folder in folders {
        if !seen.insert(folder.clone()) {
            continue;
        }
        reclaim_backup_staging(&folder, lock);
        for path in children(&folder) {
            if marked(&path) == Some(false) && !active(&path) {
                residue.note(&path);
            } else if plain(&path, false) {
                residue.warn_legacy_backup_file(&path);
            }
        }
    }
    residue
}

struct Stage {
    path: PathBuf,
    lease: Option<File>,
}

impl Drop for Stage {
    fn drop(&mut self) {
        if self.lease.is_some() && remove_payload(&self.path).is_ok() {
            drop(self.lease.take());
            let _ = remove_shell(&self.path);
        } else if self.lease.is_none() {
            let _ = fs::remove_dir(&self.path);
        }
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.path);
    }
}

pub fn staged_backup_file<T>(
    directory: &Path,
    name: &str,
    lock: LeaseLock<'_>,
    write: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    if !matches!(name, "archive.partial" | "snapshot.db") || !plain(directory, true) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid staging destination",
        ));
    }
    reclaim_backup_staging(directory, lock);
    let random = RandomState::new();
    let id = format!(
        "{PREFIX}{:016x}{:016x}",
        random.hash_one(0u8),
        random.hash_one(1u8)
    );
    let path = directory.join(&id);
    let mut builder = fs::DirBuilder::new();
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        builder.mode(0o700);
        options.mode(0o600);
    }
    builder.create(&path)?;
    let mut stage = Stage { path, lease: None };
    ACTIVE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(stage.path.clone());
    let lease = options
        .read(true)
        .write(true)
        .create_new(true)
        .open(stage.path.join(LEASE))?;
    let lease = stage.lease.insert(lease);
    lease.write_all(b" ")?;
    lease.flush()?;
    lease.seek(SeekFrom::Start(0))?;
    if lock(lease).is_ok() {
        lease.seek(SeekFrom::Start(1))?;
        lease.write_all(marker(&id).as_bytes())?;
        lease.flush()?;
    }
    write(&stage.path.join(name))
}

crate::native::patterns::compiled!(
    LEGACY_NAME_PATTERN,
    r#"\A(?:(?:tmp.+\.db|\..+\.zip\.\d+-\d+\.partial)\z)\z"#
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_stage_is_held_until_writer_unwinds() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("amateras-stage-{}", std::process::id()));
        fs::create_dir(&root)?;
        let result = staged_backup_file(&root, "snapshot.db", &|_| Ok(()), |path| {
            fs::write(path, "example")?;
            fs::write(path.with_file_name("snapshot.db-wal"), "wal")?;
            assert!(is_backup_staging(path.parent().unwrap()));
            reclaim_backup_staging(&root, &|_| Ok(()));
            assert!(path.exists());
            Err::<(), _>(io::Error::other("writer interrupted"))
        });
        assert!(result.is_err());
        assert!(children(&root).is_empty());
        fs::remove_dir(root)
    }

    #[test]
    fn unknown_live_and_legacy_files_are_never_reaped_by_name() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("amateras-reclaim-{}", std::process::id()));
        fs::create_dir(&root)?;
        let name = format!("{PREFIX}{:032x}", 1);
        let stage = root.join(&name);
        fs::create_dir(&stage)?;
        fs::write(stage.join(LEASE), " ")?;
        fs::write(root.join("tmp1.db"), "example")?;
        let report = sweep_backup_folders(&root, &root, "backups", &|_| Ok(()));
        assert_eq!(report.named.len(), 2);
        fs::write(stage.join(LEASE), format!(" {}", marker(&name)))?;
        assert!(!reclaim_one(&stage, &|_| Err(io::Error::other("busy"))));
        fs::write(stage.join("unexpected"), "example")?;
        assert!(!reclaim_one(&stage, &|_| Ok(())));
        fs::remove_file(stage.join("unexpected"))?;
        assert!(reclaim_one(&stage, &|_| Ok(())));
        assert!(root.join("tmp1.db").exists());
        fs::remove_dir_all(root)
    }
}
