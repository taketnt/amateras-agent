//! Board-local append-only worker logs, bounded rotation and per-attempt byte offsets.
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};
pub const DEFAULT_LOG_ROTATE_BYTES: u64 = 2 * 1024 * 1024;
pub const DEFAULT_LOG_BACKUP_COUNT: u64 = 1;
type OffsetMap = BTreeMap<(String, String), u64>;
static OFFSETS: LazyLock<Mutex<OffsetMap>> = LazyLock::new(|| Mutex::new(BTreeMap::new()));
static LOG_LOCK: Mutex<()> = Mutex::new(());
fn positive(v: &Value, default: u64, min: u64) -> u64 {
    v.as_u64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| {
            v.as_f64()
                .filter(|n| *n >= 0. && *n < u64::MAX as f64)
                .map(|n| n as u64)
        })
        .filter(|n| *n >= min)
        .unwrap_or(default)
}
pub fn worker_log_rotation_config(cfg: &Value) -> (u64, u64) {
    (
        positive(&cfg["worker_log_rotate_bytes"], DEFAULT_LOG_ROTATE_BYTES, 1),
        positive(&cfg["worker_log_backup_count"], DEFAULT_LOG_BACKUP_COUNT, 0),
    )
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "Invalid worker log path")
}
/// The caller passes the shared board root and already resolved current board.
pub fn worker_log_path(home: &Path, task: &str, board: Option<&str>) -> io::Result<PathBuf> {
    let slug = board.unwrap_or("").trim().to_ascii_lowercase();
    if task.is_empty()
        || task.len() > 240
        || task.chars().any(|c| c.is_control() || "/\\:".contains(c))
        || matches!(task, "." | "..")
    {
        return Err(invalid());
    }
    let mut dir = home.join("kanban");
    if !matches!(slug.as_str(), "" | "default") {
        if slug.len() > 64
            || !slug.as_bytes()[0].is_ascii_alphanumeric()
            || !slug
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return Err(invalid());
        }
        dir = dir.join("boards").join(slug);
    }
    let path = dir.join("logs").join(format!("{task}.log"));
    for p in path.ancestors().take_while(|p| *p != home) {
        match p.symlink_metadata() {
            Ok(m) if m.is_symlink() => return Err(invalid()),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(path)
}
fn rotated(path: &Path, n: u64) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{n}"));
    PathBuf::from(name)
}
fn regular(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    return Err(invalid());
                }
            }
            Ok(true)
        }
        Ok(_) => Err(invalid()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
fn privatize(file: &File) -> io::Result<()> {
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if meta.nlink() != 1 {
            return Err(invalid());
        }
        let mode = meta.permissions().mode();
        if mode & 0o007 != 0 {
            file.set_permissions(fs::Permissions::from_mode(mode & 0o7770))?;
        }
    }
    Ok(())
}
fn options() -> OpenOptions {
    let mut o = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o660);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        o.custom_flags(0x20000); // O_NOFOLLOW
        #[cfg(any(target_os = "macos", target_os = "freebsd"))]
        o.custom_flags(0x100);
    }
    o
}
fn rotate(path: &Path, max_bytes: u64, backups: u64) -> io::Result<()> {
    if !regular(path)? || path.metadata()?.len() <= max_bytes {
        return Ok(());
    }
    if backups == 0 {
        return fs::remove_file(path);
    }
    let file = options().append(true).open(path)?;
    privatize(&file)?;
    drop(file);
    let oldest = rotated(path, backups);
    if regular(&oldest)? {
        fs::remove_file(oldest)?;
    }
    // Iterate existing generations only, even for an unusually large configured retention count.
    let prefix = format!(
        "{}.",
        path.file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?
    );
    let dir = path
        .parent()
        .filter(|s| !s.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut generations: Vec<_> = fs::read_dir(dir)?
        .filter_map(|e| {
            let name = e.ok()?.file_name();
            let suffix = name.to_str()?.strip_prefix(&prefix)?;
            let n = suffix.parse::<u64>().ok()?;
            (n > 0 && n < backups && suffix == n.to_string()).then_some(n)
        })
        .collect();
    generations.sort_unstable();
    for n in generations.into_iter().rev() {
        let source = rotated(path, n);
        if regular(&source)? {
            fs::rename(source, rotated(path, n + 1))?;
        }
    }
    fs::rename(path, rotated(path, 1))
}
pub fn rotate_worker_log(path: &Path, max_bytes: u64, backups: u64) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = rotate(path, max_bytes, backups);
}
pub fn open_worker_log(path: &Path, cfg: &Value) -> io::Result<File> {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (max, backups) = worker_log_rotation_config(cfg);
    let _ = rotate(path, max, backups);
    regular(path)?;
    let f = options().append(true).create(true).open(path)?;
    privatize(&f)?;
    Ok(f)
}
pub fn open_task_worker_log(
    home: &Path,
    task: &str,
    board: Option<&str>,
    cfg: &Value,
) -> io::Result<File> {
    let path = worker_log_path(home, task, board)?;
    fs::create_dir_all(path.parent().ok_or_else(invalid)?)?;
    open_worker_log(&path, cfg)
}
pub fn worker_log_size(home: &Path, task: &str, board: Option<&str>) -> u64 {
    worker_log_path(home, task, board)
        .and_then(fs::symlink_metadata)
        .map_or(0, |m| if m.is_file() { m.len() } else { 0 })
}
fn key(task: &str, board: Option<&str>) -> (String, String) {
    (task.into(), board.unwrap_or_default().into())
}
pub fn record_spawn_log_offset(task: &str, board: Option<&str>, offset: i64) {
    OFFSETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key(task, board), offset.max(0) as u64);
}
pub fn consume_spawn_log_offset(
    task: &str,
    board: Option<&str>,
    fallback: Option<i64>,
) -> Option<u64> {
    OFFSETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key(task, board))
        .or_else(|| fallback.map(|n| n.max(0) as u64))
}
pub fn read_worker_log_from_offset(
    home: &Path,
    task: &str,
    offset: i64,
    tail_bytes: i64,
    board: Option<&str>,
) -> String {
    let read = || -> io::Result<String> {
        let path = worker_log_path(home, task, board)?;
        if !regular(&path)? {
            return Ok(String::new());
        }
        let mut file = options().read(true).open(path)?;
        let size = file.metadata()?.len();
        let start = u64::try_from(offset)
            .ok()
            .filter(|&o| o <= size)
            .unwrap_or(0);
        let seek = if tail_bytes > 0 {
            start.max(size.saturating_sub(tail_bytes as u64))
        } else {
            start
        };
        file.seek(SeekFrom::Start(seek))?;
        let mut data = Vec::new();
        file.take(size - seek).read_to_end(&mut data)?;
        let skip = if seek > start {
            data.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1)
        } else {
            0
        };
        Ok(String::from_utf8_lossy(&data[skip..]).into_owned())
    };
    read().unwrap_or_default()
}
crate::hermes_cli::config::readers! {
    KanbanCfg {
        worker_log_rotate_bytes,
        worker_log_backup_count,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    KanbanCfg {
        worker_log_backup_count,
        worker_log_rotate_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    #[test]
    fn board_and_attempt_isolation() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!(
            "amateras-worker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root)?;
        let cfg = json!({"worker_log_rotate_bytes":4});
        let task = "test-offset-82";
        open_task_worker_log(&root, task, None, &cfg)?.write_all(b"prev")?;
        open_task_worker_log(&root, task, None, &cfg)?.write_all(b"abc\nlast")?;
        assert_eq!(read_worker_log_from_offset(&root, task, 4, 6, None), "last");
        assert_eq!(worker_log_size(&root, task, Some("b")), 0);
        open_task_worker_log(&root, task, None, &cfg)?.write_all(b"new")?;
        assert_eq!(
            read_worker_log_from_offset(&root, task, 12, 4000, None),
            "new"
        );
        assert_eq!(
            rotated(&worker_log_path(&root, task, None)?, 1)
                .metadata()?
                .len(),
            12
        );
        record_spawn_log_offset(task, None, 9);
        assert_eq!(consume_spawn_log_offset(task, None, None), Some(9));
        assert_eq!(consume_spawn_log_offset(task, None, None), None);
        assert!(worker_log_path(&root, "../x", None).is_err());
        fs::remove_dir_all(root)
    }
}
