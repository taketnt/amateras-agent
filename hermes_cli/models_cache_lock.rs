//! Serialize the entire catalog read-modify-write transaction.
use crate::utils::files::atomic_json_write;
use serde_json::{json, Value};
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

static THREAD_LOCK: Mutex<()> = Mutex::new(());
pub const LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// The host supplies a cross-process file-lock guard that releases on drop.
pub fn provider_models_cache_lock<T, G>(
    path: &Path,
    acquire: impl FnOnce(&Path, Duration) -> io::Result<G>,
    visit: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let mut name = path
        .file_name()
        .ok_or_else(|| io::Error::other("missing cache file name"))?
        .to_os_string();
    name.push(".lock");
    let _thread = THREAD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _file = acquire(&path.with_file_name(name), LOCK_TIMEOUT)?;
    visit()
}

/// Cache failure is nonfatal to the caller's model listing.
pub fn write_under_cache_lock<G>(
    path: &Path,
    acquire: impl FnOnce(&Path, Duration) -> io::Result<G>,
    write: impl FnOnce() -> io::Result<()>,
) -> bool {
    provider_models_cache_lock(path, acquire, write).is_ok()
}

/// Re-read the latest file after acquiring both locks, retaining unrelated rows.
pub fn update_row<G>(
    path: &Path,
    provider: &str,
    row: &Value,
    acquire: impl FnOnce(&Path, Duration) -> io::Result<G>,
) -> bool {
    write_under_cache_lock(path, acquire, || {
        if path.is_symlink() {
            return Err(io::Error::other("invalid catalog cache path"));
        }
        let mut cache = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(e),
        };
        cache
            .as_object_mut()
            .ok_or_else(|| io::Error::other("invalid model cache"))?
            .insert(provider.to_owned(), row.clone());
        atomic_json_write(path, &cache)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_lock_skips_write() {
        let written = write_under_cache_lock(
            Path::new("models.json"),
            |lock, timeout| {
                assert_eq!(lock, Path::new("models.json.lock"));
                assert_eq!(timeout.as_secs(), 10);
                Err::<(), _>(io::ErrorKind::TimedOut.into())
            },
            || panic!("unlocked cache write"),
        );
        assert!(!written);
    }

    #[test]
    fn load_after_acquire() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "amateras-model-cache-{}-{}-{}",
            std::process::id(),
            crate::cron::jobs_time::now_epoch(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("models.json");
        std::fs::write(&file, b"{").unwrap();
        assert!(!update_row(&file, "custom", &json!(1), |_, _| Ok(())));
        assert_eq!(std::fs::read(&file).unwrap(), b"{");
        let ok = update_row(&file, "anthropic", &json!(2), |_, _| {
            std::fs::write(&file, br#"{"custom":1}"#)
        });
        assert!(ok);
        let found: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(found, json!({"custom":1,"anthropic":2}));
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
