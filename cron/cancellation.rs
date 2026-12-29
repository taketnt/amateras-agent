use super::executions::{Execution, Ledger};
use serde_json::{json, Value};
use std::{
    cell::OnceCell,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};
const DEFAULT_REASON: &str = "cancelled on request (amateras cron cancel)";
fn marker_path(home: &Path, id: &str) -> io::Result<PathBuf> {
    let id = id.trim();
    if matches!(id, "" | "." | "..") || id.contains(['/', '\\', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Not a usable execution id",
        ));
    }
    let dir = home.join("cron").join("cancels");
    if dir.is_symlink() || dir.parent().unwrap().is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir.join(format!("{id}.cancel")))
}
fn private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut opts = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.write(true).create_new(true).open(path)?;
    if let Err(e) = f.write_all(bytes) {
        drop(f);
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}
fn publish_first(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::hash::{BuildHasher, RandomState};
    let tmp = path.with_extension(format!("{}.tmp", RandomState::new().hash_one(path)));
    private_file(&tmp, bytes)?;
    let linked = fs::hard_link(&tmp, path);
    let _ = fs::remove_file(tmp);
    match linked {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(_) => match private_file(path, bytes) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            r => r,
        },
    }
}
pub fn request_cancel(home: &Path, id: &str, reason: Option<&str>) -> io::Result<PathBuf> {
    let path = marker_path(home, id)?;
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    if let Ok(entries) = dir.read_dir() {
        for e in entries.flatten() {
            if e.path().extension().is_some_and(|v| v == "cancel")
                && e.metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|m| m.elapsed().ok())
                    .is_some_and(|age| age > Duration::from_secs(86400))
            {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    if path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if !path.exists() {
        publish_first(
            &path,
            reason
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_REASON)
                .trim()
                .as_bytes(),
        )?
    }
    Ok(path)
}
pub fn cancel_requested(home: &Path, id: &str) -> bool {
    marker_path(home, id).is_ok_and(|p| !p.is_symlink() && p.is_file())
}
pub fn clear_cancel(home: &Path, id: &str) {
    if let Ok(p) = marker_path(home, id) {
        let _ = fs::remove_file(p);
    }
}
pub struct CancelRequest<'a> {
    home: &'a Path,
    id: &'a str,
    reason: OnceCell<String>,
}
impl<'a> CancelRequest<'a> {
    pub fn new(home: &'a Path, id: &'a str) -> Self {
        Self {
            home,
            id,
            reason: OnceCell::new(),
        }
    }
    pub fn is_set(&self) -> bool {
        cancel_requested(self.home, self.id)
    }
    pub fn reason(&self) -> &str {
        self.reason.get_or_init(|| {
            marker_path(self.home, self.id)
                .ok()
                .filter(|p| !p.is_symlink() && p.is_file())
                .and_then(|p| fs::read_to_string(p).ok())
                .map(|s| s.trim_start_matches('\u{feff}').trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| DEFAULT_REASON.into())
        })
    }
    pub fn finish_lost_execution(
        &self,
        ledger: &mut Ledger,
        error: &str,
    ) -> rusqlite::Result<Option<Execution>> {
        let cancelled = self.is_set();
        ledger.finish_execution(
            self.id,
            false,
            Some(if cancelled { self.reason() } else { error }),
            None,
            cancelled,
        )
    }
}
pub fn cancel_run(
    home: &Path,
    ledger: &Ledger,
    job: &str,
    reason: Option<&str>,
) -> Result<Value, Box<dyn std::error::Error>> {
    let Some(r) = ledger.cancellable_execution(job)? else {
        return Ok(
            json!({"success":true,"cancelled":false,"execution_id":null,"detail":"No run of this job is in flight — nothing to cancel."}),
        );
    };
    request_cancel(home, &r.id, reason)?;
    Ok(
        json!({"success":true,"cancelled":true,"execution_id":r.id,"status":r.status,"pid":r.pid,"detail":"Cancel requested; the run stops at its next cancel check."}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_is_scoped_to_live_execution() {
        let home = std::env::temp_dir().join(format!("amateras-cancel-{}", std::process::id()));
        let mut l =
            Ledger::from_connection(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        for id in ["", "..", "x/y", "x\\y"] {
            assert!(request_cancel(&home, id, None).is_err())
        }
        assert_eq!(
            cancel_run(&home, &l, "j", None).unwrap()["cancelled"],
            false
        );
        let id = l.create_execution("j", "scheduler", None).unwrap().id;
        let req = CancelRequest::new(&home, &id);
        assert_eq!(
            cancel_run(&home, &l, "j", Some(" first ")).unwrap()["cancelled"],
            true
        );
        request_cancel(&home, &id, Some("second")).unwrap();
        assert_eq!(req.reason(), "first");
        assert_eq!(
            req.finish_lost_execution(&mut l, "lost")
                .unwrap()
                .unwrap()
                .status,
            "cancelled"
        );
        clear_cancel(&home, &id);
        assert!(!req.is_set());
        fs::remove_dir_all(home).unwrap();
    }
}
