//! Local credential store identities and adjacent advisory lock files.
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Component, Path, PathBuf},
};

fn resolve(path: &Path, depth: usize) -> io::Result<PathBuf> {
    if depth > 40 {
        return Err(io::Error::other("too many store links"));
    }
    let mut result = if path.is_absolute() {
        PathBuf::new()
    } else {
        std::env::current_dir()?
    };
    for part in path.components() {
        match part {
            Component::CurDir => continue,
            Component::ParentDir => {
                result.pop();
            }
            Component::Normal(name) => {
                result.push(name);
                match fs::symlink_metadata(&result) {
                    Ok(meta) if meta.is_symlink() => {
                        let target = fs::read_link(&result)?;
                        result.pop();
                        result = resolve(&result.join(target), depth + 1)?;
                    }
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
            _ => result.push(part.as_os_str()),
        }
    }
    Ok(result)
}

pub fn resolved_key(path: &Path) -> PathBuf {
    fs::canonicalize(path)
        .or_else(|_| resolve(path, 0))
        .unwrap_or_else(|_| path.to_owned())
}

pub fn same_dir(left: &Path, right: &Path) -> bool {
    #[cfg(unix)]
    if let (Ok(a), Ok(b)) = (fs::metadata(left), fs::metadata(right)) {
        use std::os::unix::fs::MetadataExt;
        if a.ino() != 0 && b.ino() != 0 {
            return a.dev() == b.dev() && a.ino() == b.ino();
        }
    }
    resolved_key(left) == resolved_key(right)
}

fn lock_name(path: &Path, append_suffix: bool) -> PathBuf {
    if append_suffix {
        let mut name = path.as_os_str().to_owned();
        name.push(".lock");
        PathBuf::from(name)
    } else {
        path.with_extension("lock")
    }
}

/// Only a confirmed missing target lock in an unwritable directory may fall back
/// to a per-link lock. The host can provide an effective-access check for ACLs.
pub fn store_lock_path_with(
    auth_path: &Path,
    append_suffix: bool,
    can_write: impl FnOnce(&Path) -> bool,
) -> PathBuf {
    let local = lock_name(auth_path, append_suffix);
    if !auth_path.is_symlink() {
        return local;
    }
    let shared = lock_name(&resolved_key(auth_path), append_suffix);
    if shared == local
        || shared.try_exists().unwrap_or(true)
        || shared.parent().is_some_and(can_write)
    {
        shared
    } else {
        local
    }
}

pub fn store_lock_path(auth_path: &Path, append_suffix: bool) -> PathBuf {
    store_lock_path_with(auth_path, append_suffix, |dir| {
        fs::metadata(dir).is_ok_and(|m| m.is_dir() && !m.permissions().readonly())
    })
}

/// Open the lock handle without truncating a current owner's stamp.
pub fn open_lock_file(path: &Path, mode: &str) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    match mode {
        "r" => {}
        "r+" => {
            opts.write(true);
        }
        "a" | "a+" => {
            opts.append(true).create(true).read(mode == "a+");
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid lock mode",
            ))
        }
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    match opts.open(path) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && path.exists() => File::open(path),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes_and_missing_directories() {
        assert_eq!(
            lock_name(Path::new("auth.json"), false),
            Path::new("auth.lock")
        );
        assert_eq!(lock_name(Path::new(".env"), true), Path::new(".env.lock"));
        assert_eq!(
            lock_name(Path::new("config.yaml"), true),
            Path::new("config.yaml.lock")
        );
        assert!(same_dir(
            Path::new("new/./profile"),
            Path::new("new/profile")
        ));
    }

    #[cfg(unix)]
    #[test]
    fn shared_lock_wins_even_when_read_only_and_retargeting_is_observed() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("amateras-store-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let link = root.join("auth.json");
        let shared = root.join("shared.lock");
        symlink("shared.json", &link).unwrap();
        assert_eq!(
            store_lock_path_with(&link, false, |_| false),
            root.join("auth.lock")
        );
        assert_eq!(store_lock_path(&link, false), shared);
        drop(open_lock_file(&shared, "a+").unwrap());
        assert_eq!(store_lock_path_with(&link, false, |_| false), shared);
        fs::remove_file(&link).unwrap();
        symlink("second.json", &link).unwrap();
        assert_eq!(store_lock_path(&link, false), root.join("second.lock"));
        fs::remove_file(link).unwrap();
        fs::remove_file(shared).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
