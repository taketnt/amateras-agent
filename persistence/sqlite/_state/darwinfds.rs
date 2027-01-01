//! macOS descriptor snapshots using the OS-provided lsof executable.
//! No native FFI. Failures and timeouts are distinct from an empty snapshot.
use std::{
    fs, io,
    path::{Path, PathBuf},
};
#[derive(Debug, Clone)]
pub struct Descriptor {
    pub pid: u32,
    pub path: PathBuf,
    pub device: Option<u64>,
    pub inode: Option<u64>,
}
pub fn parse_lsof(data: &[u8]) -> Vec<Descriptor> {
    let mut pid = 0;
    let mut dev = None;
    let mut ino = None;
    let mut rows = Vec::new();
    for field in data.split(|&b| b == 0) {
        let field = field.strip_prefix(b"\n").unwrap_or(field);
        let Some((&tag, v)) = field.split_first() else {
            continue;
        };
        let s = String::from_utf8_lossy(v);
        match tag {
            b'p' => {
                pid = s.parse().unwrap_or(0);
                dev = None;
                ino = None;
            }
            b'f' => {
                dev = None;
                ino = None;
            }
            b'D' => dev = u64::from_str_radix(s.trim_start_matches("0x"), 16).ok(),
            b'i' => ino = s.parse().ok(),
            b'n' if pid > 0 && s.starts_with('/') => {
                #[cfg(unix)]
                let path = {
                    use std::os::unix::ffi::OsStrExt;
                    PathBuf::from(std::ffi::OsStr::from_bytes(v))
                };
                #[cfg(not(unix))]
                let path = PathBuf::from(s.as_ref());
                rows.push(Descriptor {
                    pid,
                    path,
                    device: dev,
                    inode: ino,
                });
            }
            _ => {}
        }
    }
    rows
}
#[cfg(target_os = "macos")]
pub fn iter_darwin_fd_targets() -> io::Result<Vec<Descriptor>> {
    use std::{
        io::Read,
        process::{Command, Stdio},
        sync::Mutex,
        thread,
        time::{Duration, Instant},
    };
    static SCAN: Mutex<()> = Mutex::new(());
    let _scan = SCAN
        .try_lock()
        .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
    let mut proc = Command::new("/usr/sbin/lsof")
        .args(["-nP", "-F0pfDin"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stream = proc
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing lsof output"))?;
    let reader = thread::spawn(move || {
        let mut data = Vec::new();
        stream.take(64 * 1024 * 1024).read_to_end(&mut data)?;
        if data.len() >= 64 * 1024 * 1024 {
            return Err(io::Error::other("lsof snapshot too large"));
        }
        Ok(data)
    });
    let start = Instant::now();
    loop {
        match proc.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(io::Error::other("lsof scan failed")),
            Ok(None) if start.elapsed() < Duration::from_secs(5) => {
                thread::sleep(Duration::from_millis(25))
            }
            _ => {
                let _ = proc.kill();
                let _ = proc.wait();
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
    }
    let raw = reader
        .join()
        .map_err(|_| io::Error::other("lsof reader stopped"))??;
    Ok(parse_lsof(&raw))
}
#[cfg(not(target_os = "macos"))]
pub fn iter_darwin_fd_targets() -> io::Result<Vec<Descriptor>> {
    Err(io::ErrorKind::Unsupported.into())
}
pub fn scan_sidecar_holders(path: &Path) -> io::Result<Vec<(u32, PathBuf)>> {
    use super::holders::{canonical_sqlite_path, with_suffix};
    let base = super::common::canonical(path);
    let mut found = vec![];
    for fd in iter_darwin_fd_targets()? {
        let actual = canonical_sqlite_path(&fd.path);
        if ["-wal", "-shm"]
            .iter()
            .any(|s| actual == with_suffix(&base, s))
        {
            let changed = match (fd.device, fd.inode) {
                (Some(d), Some(i)) => super::common::stat_db_file_identity(&actual) != Some((d, i)),
                _ => fs::metadata(&actual).is_err() || actual != fd.path,
            };
            if changed {
                found.push((fd.pid, fd.path))
            }
        }
    }
    Ok(found)
}

pub const DARWIN_PROC_FD_INFO_SIZE: usize = 8;
pub const DARWIN_FD_RECORD_SIZE: usize = 1200;
pub const DARWIN_FD_SCAN_TIMEOUT_SECONDS: f64 = 5.0;
pub const DARWIN_FD_SCAN_RETRY_DELAY_SECONDS: f64 = 1.0;
