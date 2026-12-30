//! Exclusive spill files. Existing entries are never opened for truncation.
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

fn denied(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, msg)
}
fn create_dir(path: &Path, private: bool) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(if private { 0o700 } else { 0o777 });
    #[cfg(not(unix))]
    if private {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "private directory ACL unavailable",
        ));
    }
    builder.create(path)?;
    if !path.symlink_metadata()?.is_dir() {
        return Err(denied("expected a real directory"));
    }
    Ok(())
}
#[cfg(unix)]
fn checked_directory(path: &Path) -> io::Result<File> {
    let meta = path.symlink_metadata()?;
    if !meta.is_dir() {
        return Err(denied("expected a real directory"));
    }
    let dir = File::open(path)?;
    let actual = dir.metadata()?;
    if (actual.dev(), actual.ino()) != (meta.dev(), meta.ino()) {
        return Err(denied("directory replaced"));
    }
    Ok(dir)
}
pub fn ensure_spill_dir(path: &Path, private: bool, keep_group: bool) -> io::Result<PathBuf> {
    create_dir(path, private)?;
    #[cfg(unix)]
    if private {
        let dir = checked_directory(path)?;
        let mode = dir.metadata()?.mode() & 0o7777;
        let want = if keep_group { mode & !0o007 } else { 0o700 };
        if mode != want {
            dir.set_permissions(fs::Permissions::from_mode(want))?
        }
    }
    Ok(path.to_owned())
}
#[cfg(target_os = "linux")]
fn real_uid() -> io::Result<u32> {
    fs::read_to_string("/proc/self/status")?
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| denied("cannot verify current user"))
}

#[cfg(target_os = "macos")]
fn real_uid() -> io::Result<u32> {
    // Use the system utility directly. Neither PATH nor a caller-supplied UID is authoritative.
    let result = std::process::Command::new("/usr/bin/id")
        .arg("-ru")
        .env_clear()
        .output()?;
    if !result.status.success() {
        return Err(denied("cannot verify current user"));
    }
    std::str::from_utf8(&result.stdout)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .ok_or_else(|| denied("cannot verify current user"))
}

pub fn ensure_owned_private_dir(path: &Path) -> io::Result<PathBuf> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        create_dir(path, true)?;
        let dir = checked_directory(path)?;
        let meta = dir.metadata()?;
        if meta.uid() != real_uid()? {
            return Err(denied("spill directory owned by another user"));
        }
        if meta.mode() & 0o077 != 0 {
            dir.set_permissions(fs::Permissions::from_mode(0o700))?
        }
        Ok(path.to_owned())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "directory owner verification unavailable",
        ))
    }
}
pub fn open_exclusive(path: &Path, private: bool, overwrite: bool) -> io::Result<File> {
    #[cfg(not(unix))]
    if private {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "private file ACL unavailable",
        ));
    }
    if overwrite {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(if private { 0o600 } else { 0o666 });
    options.write(true).create_new(true).open(path)
}
pub fn write_text_exclusive(
    path: &Path,
    text: &str,
    private: bool,
    overwrite: bool,
) -> io::Result<()> {
    open_exclusive(path, private, overwrite)?.write_all(text.as_bytes())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn replacing_links_cannot_truncate_the_target() {
        let dir = std::env::temp_dir().join(format!("amateras-spill-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        ensure_spill_dir(&dir, true, false).unwrap();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o750)).unwrap();
            ensure_owned_private_dir(&dir).unwrap();
            let alias = dir.join("alias");
            std::os::unix::fs::symlink(&dir, &alias).unwrap();
            assert!(ensure_owned_private_dir(&alias).is_err());
        }
        assert_eq!(dir.metadata().unwrap().mode() & 0o077, 0);
        let target = dir.join("target");
        let link = dir.join("link");
        fs::write(&target, "original").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(ensure_spill_dir(&link, true, false).is_err());
        assert!(write_text_exclusive(&link, "new", true, false).is_err());
        write_text_exclusive(&link, "new", true, true).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        assert_eq!(fs::read_to_string(&link).unwrap(), "new");
        assert_eq!(link.metadata().unwrap().mode() & 0o077, 0);
        assert!(open_exclusive(&dir, true, true).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
