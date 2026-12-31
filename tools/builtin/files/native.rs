//! Constrained local I/O. Only the tool facade may issue mutations after tool authorization.
//! Use a private workspace with a single writer. Atomic replacement is not a filesystem CAS.
use super::guards::{sensitive_path, validate_relative};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
pub const MAX_BYTES: usize = 50 * 1024 * 1024;
pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn denied() -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, "workspace path denied")
}
#[cfg(target_os = "linux")]
fn fd_path(file: &File) -> PathBuf {
    use std::os::fd::AsRawFd;
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}
#[cfg(not(target_os = "linux"))]
fn fd_path(_: &File) -> PathBuf {
    unreachable!("workspace opening refused")
}
#[cfg(target_os = "linux")]
fn open_safe(path: &Path, dir: bool) -> io::Result<File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    // Linux O_NOFOLLOW, O_NONBLOCK and O_DIRECTORY. Do not open a device or FIFO.
    let m = fs::symlink_metadata(path)?;
    if (dir && !m.is_dir()) || (!dir && (!m.is_file() || m.nlink() != 1)) {
        return Err(denied());
    }
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(0o400000 | 0o4000 | if dir { 0o200000 } else { 0 })
        .open(path)?;
    let now = f.metadata()?;
    if m.dev() != now.dev() || m.ino() != now.ino() || (!dir && now.nlink() != 1) {
        return Err(denied());
    }
    Ok(f)
}
#[cfg(not(target_os = "linux"))]
fn open_safe(_: &Path, _: bool) -> io::Result<File> {
    Err(io::Error::new(
        ErrorKind::Unsupported,
        "directory handles unavailable",
    ))
}
pub struct Workspace {
    root: PathBuf,
    handle: File,
}
impl Workspace {
    pub fn open(root: &Path, authorize: impl FnOnce(&Path) -> bool) -> io::Result<Self> {
        if !root.is_absolute() {
            return Err(denied());
        }
        let root = root.canonicalize()?;
        if root.parent().is_none() || sensitive_path(&root) || !authorize(&root) {
            return Err(denied());
        }
        let handle = open_safe(&root, true)?;
        if fd_path(&handle).canonicalize()? != root {
            return Err(denied());
        }
        Ok(Self { root, handle })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub(super) fn directory(&self, relative: &str, create: bool) -> io::Result<File> {
        let mut current = self.handle.try_clone()?;
        if !relative.is_empty() {
            validate_relative(relative).map_err(|_| denied())?;
            for name in relative.split('/') {
                let p = fd_path(&current).join(name);
                current = match open_safe(&p, true) {
                    Err(e) if create && e.kind() == ErrorKind::NotFound => {
                        fs::create_dir(&p)?;
                        open_safe(&p, true)?
                    }
                    v => v?,
                };
            }
        }
        if fd_path(&current).canonicalize()? != self.root.join(relative) {
            return Err(denied());
        }
        Ok(current)
    }
    fn target(&self, relative: &str, create: bool) -> io::Result<(File, PathBuf)> {
        validate_relative(relative).map_err(|_| denied())?;
        let (dir, name) = relative.rsplit_once('/').unwrap_or(("", relative));
        let handle = self.directory(dir, create)?;
        let p = fd_path(&handle).join(name);
        Ok((handle, p))
    }
    // Inspect without reading file contents. A denied or invalid literal
    // path must never trigger a fallback to splitting the user's input.
    pub(super) fn search_metadata(&self, path: &str) -> io::Result<fs::Metadata> {
        if path.is_empty() {
            return self.handle.metadata();
        }
        let (_parent, target) = self.target(path, false)?;
        let meta = fs::symlink_metadata(target)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.is_file() && meta.nlink() != 1 {
                return Err(denied());
            }
        }
        if !meta.is_file() && !meta.is_dir() {
            return Err(denied());
        }
        Ok(meta)
    }
    pub(super) fn entries(&self, relative: &str) -> io::Result<Vec<(String, fs::Metadata)>> {
        let dir = self.directory(relative, false)?;
        let mut items = vec![];
        for entry in fs::read_dir(fd_path(&dir))?.take(100_001) {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if validate_relative(&name).is_err() {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if !meta.is_dir() && !meta.is_file() {
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.is_file() && meta.nlink() != 1 {
                    continue;
                }
            }
            items.push((name, meta));
        }
        if items.len() > 100_000 {
            return Err(io::Error::other("directory too large"));
        }
        items.sort_by(|a, b| b.1.is_dir().cmp(&a.1.is_dir()).then(a.0.cmp(&b.0)));
        Ok(items)
    }
    pub(super) fn probe(&self, path: &str, full: bool) -> io::Result<Option<Vec<u8>>> {
        let (_dir, p) = match self.target(path, false) {
            Ok(t) => t,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let file = match open_safe(&p, false) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let m = file.metadata()?;
        if full && m.len() > MAX_BYTES as u64 {
            return Err(io::Error::other("file exceeds 50 MiB"));
        }
        let mut data = Vec::new();
        (&file)
            .take(if full { MAX_BYTES as u64 + 1 } else { 4096 })
            .read_to_end(&mut data)?;
        let end = file.metadata()?;
        if full
            && (data.len() as u64 != m.len()
                || m.len() != end.len()
                || m.modified()? != end.modified()?)
        {
            return Err(io::Error::other("file changed during read"));
        }
        Ok(Some(data))
    }
    pub(super) fn sha256_of(&self, path: &str) -> io::Result<Option<String>> {
        Ok(self.probe(path, true)?.map(|v| digest(&v)))
    }
    pub(super) fn atomic_write(
        &self,
        path: &str,
        data: &[u8],
        expected: Option<&str>,
    ) -> io::Result<()> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if data.len() > MAX_BYTES {
            return Err(io::Error::other("file exceeds 50 MiB"));
        }
        let (dir, p) = self.target(path, true)?;
        let tmp = fd_path(&dir).join(format!(
            ".amateras-tmp.{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        let result = (|| {
            f.write_all(data)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                if let Ok(m) = fs::symlink_metadata(&p) {
                    if !m.is_file() || m.nlink() != 1 {
                        return Err(denied());
                    }
                    f.set_permissions(fs::Permissions::from_mode(m.mode() & 0o777))?;
                }
                let actual = fs::symlink_metadata(&tmp)?;
                let written = f.metadata()?;
                if actual.ino() != written.ino()
                    || actual.dev() != written.dev()
                    || actual.nlink() != 1
                {
                    return Err(denied());
                }
            }
            f.sync_all()?;
            if self.sha256_of(path)?.as_deref() != expected {
                return Err(io::Error::other("stale file version"));
            }
            if expected.is_none() {
                fs::hard_link(&tmp, &p)?;
                fs::remove_file(&tmp)?;
            } else {
                fs::rename(&tmp, &p)?;
            }
            dir.sync_all()?;
            if self.sha256_of(path)?.as_deref() != Some(digest(data).as_str()) {
                return Err(io::Error::other("write verification failed"));
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    pub(super) fn remove(&self, path: &str, expected: &str) -> io::Result<()> {
        let (dir, p) = self.target(path, false)?;
        if self.sha256_of(path)?.as_deref() != Some(expected) {
            return Err(io::Error::other("stale file version"));
        }
        fs::remove_file(p)?;
        dir.sync_all()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn workspace_rejects_links_and_stale_writes() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("amateras-file-scope-{}", std::process::id()));
        fs::create_dir(&root)?;
        let result = (|| {
            let ws = Workspace::open(&root, |p| p == root)?;
            ws.atomic_write("sample.txt", b"one", None)?;
            let old = ws.sha256_of("sample.txt")?.unwrap();
            ws.atomic_write("sample.txt", b"two", Some(&old))?;
            assert!(ws.atomic_write("sample.txt", b"three", Some(&old)).is_err());
            assert_eq!(ws.probe("sample.txt", true)?, Some(b"two".to_vec()));
            std::os::unix::fs::symlink("sample.txt", root.join("alias"))?;
            assert!(ws.probe("alias", true).is_err());
            fs::hard_link(root.join("sample.txt"), root.join("duplicate"))?;
            assert!(ws.probe("sample.txt", true).is_err());
            assert!(ws.probe("../file", true).is_err());
            Ok(())
        })();
        fs::remove_dir_all(root)?;
        result
    }
}
