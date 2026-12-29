//! Owner-only staging and durable publication of local backups.
use super::backup_staging::{staged_backup_file, LeaseLock};
use crate::utils::files::{fsync_directory, rmtree_readonly};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn sync_parents(destination: &Path) {
    let root = parent(destination);
    fsync_directory(root);
    fsync_directory(parent(root));
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let _ = path;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let dir = File::open(path)?;
        match dir.sync_all() {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
                ) =>
            {
                Ok(())
            }
            result => result,
        }
    }
}

fn private(path: &Path, directory: bool) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(io::Error::other("unexpected backup entry type"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if !directory && meta.nlink() != 1 {
            return Err(io::Error::other("hard-linked backup file"));
        }
        let mode = if directory { 0o700 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("backup reparse point"));
        }
        if !directory {
            let mut permissions = meta.permissions();
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
        }
    }
    Ok(())
}

fn normalize_tree(staging: &Path) -> io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut dirs = vec![staging.to_owned()];
    let mut files = Vec::new();
    let mut index = 0;
    while index < dirs.len() {
        private(&dirs[index], true)?;
        for entry in fs::read_dir(&dirs[index])? {
            let item = entry?;
            let kind = item.file_type()?;
            if kind.is_dir() {
                dirs.push(item.path());
            } else if !kind.is_symlink() {
                private(&item.path(), false)?;
                files.push(item.path());
            }
        }
        index += 1;
    }
    Ok((files, dirs))
}

fn sync_tree(files: &[PathBuf], dirs: &[PathBuf]) -> io::Result<()> {
    for path in files {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?
            .sync_all()?;
    }
    for dir in dirs.iter().rev() {
        sync_directory(dir)?;
    }
    Ok(())
}

/// Both paths must be direct children of a dedicated, private backup directory.
/// The caller owns the staging tree and must not mutate it during publication.
pub fn publish_private_tree(staging: &Path, destination: &Path) -> io::Result<()> {
    let root = parent(destination);
    if staging == destination
        || parent(staging) != root
        || staging.file_name().is_none()
        || destination.file_name().is_none()
        || root.file_name().is_none()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid snapshot paths",
        ));
    }
    private(root, true)?;
    let (files, dirs) = normalize_tree(staging)?;
    if let Err(error) = sync_tree(&files, &dirs) {
        let _ = rmtree_readonly(staging, true);
        return Err(error);
    }
    fs::rename(staging, destination)?;
    sync_parents(destination);
    Ok(())
}

/// Without a host lock, leave the staging area unmarked. Such stages are never
/// reclaimed after a crash. Hosts with kernel locking should call the locked variant.
pub fn atomic_output_path(
    final_path: &Path,
    writer: impl FnOnce(&mut File) -> io::Result<()>,
    publish_path: impl FnOnce(&Path) -> Option<PathBuf>,
) -> io::Result<Option<PathBuf>> {
    let unavailable = |_: &File| Err(io::Error::from(io::ErrorKind::Unsupported));
    atomic_output_path_with_lock(final_path, &unavailable, writer, publish_path)
}

/// The writer finishes its archive before the destination is selected. Returning
/// None discards the partial, while another destination diverts an incomplete copy.
pub fn atomic_output_path_with_lock(
    final_path: &Path,
    lock: LeaseLock<'_>,
    writer: impl FnOnce(&mut File) -> io::Result<()>,
    publish_path: impl FnOnce(&Path) -> Option<PathBuf>,
) -> io::Result<Option<PathBuf>> {
    if final_path.is_symlink() {
        return Err(io::Error::other("backup target is a symbolic link"));
    }
    staged_backup_file(parent(final_path), "archive.partial", lock, |partial| {
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .read(true)
            .write(true)
            .create_new(true)
            .open(partial)?;
        writer(&mut file)?;
        file.flush()?;
        let Some(destination) = publish_path(final_path) else {
            return Ok(None);
        };
        file.sync_all()?;
        drop(file);
        fs::rename(partial, &destination)?;
        sync_parents(&destination);
        Ok(Some(destination))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_discarded_and_diverted_archives_preserve_the_previous_backup() -> io::Result<()>
    {
        let root = std::env::temp_dir().join(format!("amateras-archive-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("backup.zip");
        fs::write(&path, "before")?;
        let result = atomic_output_path(
            &path,
            |f| {
                f.write_all(b"partial")?;
                Err(io::Error::other("interrupted"))
            },
            |_| panic!(),
        );
        assert!(result.is_err());
        assert!(atomic_output_path(&path, |_| Ok(()), |_| None)?.is_none());
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        let dst = root.join("incomplete.zip");
        atomic_output_path(&path, |f| f.write_all(b"other"), |_| Some(dst.clone()))?;
        assert_eq!(fs::read(&dst)?, b"other");
        assert_eq!(fs::read(&path)?, b"before");
        atomic_output_path(&path, |f| f.write_all(b"new"), |p| Some(p.to_owned()))?;
        assert_eq!(fs::read(&path)?, b"new");
        fs::remove_dir_all(root)
    }

    #[test]
    fn published_tree_is_private_and_complete() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("amateras-snapshot-{}", std::process::id()));
        fs::create_dir(&root)?;
        let stage = root.join("staged");
        let dest = root.join("published");
        fs::create_dir(&stage)?;
        fs::write(stage.join("payload"), "example")?;
        publish_private_tree(&stage, &dest)?;
        assert!(!stage.exists());
        assert_eq!(fs::read(dest.join("payload"))?, b"example");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(dest.metadata()?.permissions().mode() & 0o777, 0o700);
            assert_eq!(
                dest.join("payload").metadata()?.permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(root)
    }
}
