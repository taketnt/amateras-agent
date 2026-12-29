//! Per-home migration lock and acknowledgement between a parent and its detached worker.
//! The kernel lock is authoritative. The PID file content is a diagnostic hint only.
use crate::utils::files::{atomic_write, WriteOptions};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

pub const LOCK_NAME: &str = "run.lock";
pub const STATUS_COMMAND: &str = "amateras gateway migrate --backends --status";
pub const ACK_WAIT_SECONDS: u64 = 60;

fn directory(home: &Path) -> io::Result<PathBuf> {
    let dir = home.join("backend_migration");
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir)?;
    if dir.is_symlink() || !dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid migration directory",
        ));
    }
    Ok(dir)
}

pub fn lock_path(home: &Path) -> PathBuf {
    home.join("backend_migration").join(LOCK_NAME)
}

fn read_small(path: &Path) -> Option<String> {
    if path.parent()?.is_symlink() || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(4097)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= 4096).then(|| text.trim_start_matches('\u{feff}').to_owned())
}

pub fn holder_pid(home: &Path) -> Option<u32> {
    read_small(&lock_path(home))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The supplied callback must take a non-blocking OS lock on the open file.
/// Closing the last handle releases the lock even on an abnormal process exit.
#[derive(Default)]
pub struct MigrationLock {
    held: Option<(PathBuf, File)>,
}

impl MigrationLock {
    pub fn acquire(
        &mut self,
        home: &Path,
        try_lock: impl FnOnce(&File) -> io::Result<bool>,
    ) -> io::Result<bool> {
        if let Some((root, _)) = &self.held {
            return Ok(root == home);
        }
        let path = directory(home)?.join(LOCK_NAME);
        if path.is_symlink() || (path.exists() && !path.is_file()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid lock file",
            ));
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = file.metadata()?;
            let entry = path.symlink_metadata()?;
            if !entry.is_file()
                || meta.nlink() != 1
                || meta.ino() != entry.ino()
                || meta.dev() != entry.dev()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "lock identity changed",
                ));
            }
        }
        if !try_lock(&file)? {
            return Ok(false);
        }
        let _ = file
            .rewind()
            .and_then(|_| file.set_len(0))
            .and_then(|_| writeln!(file, "{}", std::process::id()))
            .and_then(|_| file.flush());
        self.held = Some((home.to_owned(), file));
        Ok(true)
    }

    pub fn release(&mut self) {
        self.held = None;
    }
}

pub fn status_command(home: &Path, standard_root: &Path, powershell: bool) -> String {
    let (root, name) = if home == standard_root || home.as_os_str().is_empty() {
        (standard_root, Some("default"))
    } else if let (Some(dir), Some(name)) =
        (home.parent(), home.file_name().and_then(|s| s.to_str()))
    {
        if dir.ends_with("profiles")
            && name.len() <= 64
            && name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            (dir.parent().unwrap_or(home), Some(name))
        } else {
            (home, None)
        }
    } else {
        (home, None)
    };
    let mut command = String::from("amateras");
    if let Some(profile) = name {
        command.push_str(&format!(" -p {profile}"));
    }
    command.push_str(" gateway migrate --backends --status");
    if root == standard_root {
        return command;
    }
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_owned());
    let path = root.to_string_lossy();
    if powershell {
        let mut value = String::new();
        for c in path.chars() {
            if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') {
                value.push(c);
            }
            value.push(c);
        }
        format!("$env:AMATERAS_HOME='{value}'; {command}")
    } else {
        format!("AMATERAS_HOME='{}' {command}", path.replace('\'', "'\\''"))
    }
}

pub fn busy_message(pid: Option<u32>, command: &str) -> String {
    let who = pid.map(|p| format!(" (pid {p})")).unwrap_or_default();
    format!("A backend migration is already running for this home{who}. Nothing changed. Watch it with {command}")
}

pub fn print_busy(home: &Path, standard_root: &Path, as_json: bool, mode: &str) -> String {
    let cmd = status_command(home, standard_root, cfg!(windows));
    let pid = holder_pid(home);
    let message = busy_message(pid, &cmd);
    if as_json {
        json!({
            "applied":false,"mode":mode,"error":"already_running","message":message,
            "holder_pid":pid,"status_command":cmd,
        })
        .to_string()
    } else {
        format!("✗ {message}")
    }
}

pub fn new_ack_token(
    secure_random: impl FnOnce(&mut [u8; 8]) -> io::Result<()>,
) -> io::Result<String> {
    let mut bytes = [0; 8];
    secure_random(&mut bytes)?;
    Ok(bytes.map(|b| format!("{b:02x}")).join(""))
}

fn ack_path(home: &Path, token: &str) -> Option<PathBuf> {
    if token.is_empty() || !token.chars().all(char::is_alphanumeric) {
        return None;
    }
    Some(
        home.join("backend_migration")
            .join(format!("detach-ack-{token}.json")),
    )
}

pub fn write_ack(home: &Path, token: &str, locked: bool) -> io::Result<()> {
    let Some(path) = ack_path(home, token) else {
        return Ok(());
    };
    directory(home)?;
    let pid = if locked { None } else { holder_pid(home) };
    let data = json!({"locked":locked,"pid":std::process::id(),"holder_pid":pid});
    let options = WriteOptions {
        mode: Some(0o600),
        create_mode: Some(0o600),
        ..Default::default()
    };
    atomic_write(&path, &options, |f| {
        f.write_all(data.to_string().as_bytes())
    })
}

pub fn prune_stale_acks(home: &Path, now: SystemTime) {
    let dir = home.join("backend_migration");
    if dir.is_symlink() {
        return;
    }
    let Ok(files) = fs::read_dir(dir) else {
        return;
    };
    for entry in files.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("detach-ack-") || !name.ends_with(".json") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file()
            && meta
                .modified()
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > Duration::from_secs(ACK_WAIT_SECONDS))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub fn wait_ack(home: &Path, token: &str, timeout: Option<Duration>) -> Option<Value> {
    let path = ack_path(home, token)?;
    let start = Instant::now();
    let limit = timeout.unwrap_or(Duration::from_secs(ACK_WAIT_SECONDS));
    loop {
        if let Some(data) = read_small(&path)
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(Value::is_object)
        {
            fs::remove_file(&path).ok()?;
            return Some(data);
        }
        let left = limit.saturating_sub(start.elapsed());
        if left.is_zero() {
            return None;
        }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_ack_and_non_destructive_contention() {
        let home = std::env::temp_dir().join(format!("amateras-migration-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let mut lock = MigrationLock::default();
        assert!(lock.acquire(&home, |_| Ok(true)).unwrap());
        assert!(lock.acquire(&home, |_| panic!()).unwrap());
        let mut loser = MigrationLock::default();
        assert!(!loser.acquire(&home, |_| Ok(false)).unwrap());
        assert_eq!(holder_pid(&home), Some(std::process::id()));
        let token = new_ack_token(|b| {
            b.fill(1);
            Ok(())
        })
        .unwrap();
        assert_eq!(token.len(), 16);
        write_ack(&home, &token, false).unwrap();
        let ack = wait_ack(&home, &token, Some(Duration::ZERO)).unwrap();
        assert_eq!(ack["locked"], false);
        assert_eq!(ack["holder_pid"], std::process::id());
        assert!(wait_ack(&home, &token, Some(Duration::ZERO)).is_none());
        assert!(ack_path(&home, "../bad").is_none());
        lock.release();
        fs::remove_file(lock_path(&home)).unwrap();
        fs::remove_dir(home.join("backend_migration")).unwrap();
        fs::remove_dir(home).unwrap();
    }

    #[test]
    fn status_pins_standard_profile() {
        let root = Path::new("standard");
        assert_eq!(
            status_command(&root.join("profiles/a"), root, false),
            "amateras -p a gateway migrate --backends --status"
        );
    }
}
