//! Drain stderr even when the log cannot be written. The caller provides profile-scoped redaction.
use std::{
    fs::{self, OpenOptions},
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
pub const LOG_NAME: &str = "managed-worker.log";
pub const MAX_LOG_BYTES: usize = 1024 * 1024;
pub const MAX_LINE_BYTES: usize = 64 * 1024;
pub const KEPT_LINE_CHARS: usize = 4096;
static WRITE: Mutex<()> = Mutex::new(());
pub fn worker_log_path(profile: &Path) -> Option<PathBuf> {
    profile
        .is_absolute()
        .then(|| profile.join("logs").join(LOG_NAME))
}
fn append(path: &Path, data: &[u8]) -> io::Result<()> {
    let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    if parent.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let size = match path.symlink_metadata() {
        Ok(m) if m.is_file() => m.len(),
        Ok(_) => return Err(io::ErrorKind::PermissionDenied.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e),
    };
    if size > 0 && size.saturating_add(data.len() as u64) > MAX_LOG_BYTES as u64 {
        fs::rename(path, path.with_file_name(format!("{LOG_NAME}.1")))?;
    }
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if file.metadata()?.nlink() != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(&data[..data.len().min(MAX_LOG_BYTES)])
}
pub fn drain_worker_stderr(
    mut stream: impl BufRead,
    path: &Path,
    pid: u32,
    scrub: impl Fn() -> Vec<String>,
    redact: impl Fn(&str) -> Option<String>,
) -> io::Result<usize> {
    let mut skipping = false;
    let mut dropped = 0;
    let mut chunk = Vec::new();
    loop {
        chunk.clear();
        if stream
            .by_ref()
            .take(MAX_LINE_BYTES as u64)
            .read_until(b'\n', &mut chunk)?
            == 0
        {
            return Ok(dropped);
        }
        let whole = chunk.ends_with(b"\n");
        let skip = skipping;
        skipping = !whole;
        if skip {
            continue;
        }
        let mut line = String::from_utf8_lossy(&chunk).into_owned();
        let mut secrets = scrub();
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        for value in secrets.into_iter().filter(|s| !s.is_empty()) {
            line = line.replace(&value, "***")
        }
        let Some(clean) = redact(&line) else {
            dropped += 1;
            continue;
        };
        let body = if whole {
            clean
        } else {
            clean.chars().take(KEPT_LINE_CHARS).collect::<String>() + " [truncated]\n"
        };
        if append(path, format!("[pid {pid}] {body}").as_bytes()).is_err() {
            dropped += 1
        }
    }
}
