use super::executions::{Execution, Ledger};
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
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
            if e.path()
                .extension()
                .is_some_and(|v| v == "cancel" || v == "tmp")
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
    reason: OnceLock<String>,
}
impl<'a> CancelRequest<'a> {
    pub fn new(home: &'a Path, id: &'a str) -> Self {
        Self {
            home,
            id,
            reason: OnceLock::new(),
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

/// Cooperative sources are polled by workers without a forwarding thread.
pub trait CancelEvent: Sync {
    fn is_set(&self) -> bool;
    fn set(&self) -> io::Result<()>;
    fn reason(&self) -> Option<&str> {
        None
    }
}

impl CancelEvent for std::sync::atomic::AtomicBool {
    fn is_set(&self) -> bool {
        self.load(std::sync::atomic::Ordering::Acquire)
    }

    fn set(&self) -> io::Result<()> {
        self.store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}

impl CancelEvent for CancelRequest<'_> {
    fn is_set(&self) -> bool {
        CancelRequest::is_set(self)
    }

    fn set(&self) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "A cancel request is set by the requesting process, not the run",
        ))
    }

    fn reason(&self) -> Option<&str> {
        Some(CancelRequest::reason(self))
    }
}

pub struct CombinedCancelEvent<'a> {
    events: Vec<&'a dyn CancelEvent>,
}

impl<'a> CombinedCancelEvent<'a> {
    pub fn new(events: &[Option<&'a dyn CancelEvent>]) -> Self {
        Self {
            events: events.iter().flatten().copied().collect(),
        }
    }
}

impl CancelEvent for CombinedCancelEvent<'_> {
    fn is_set(&self) -> bool {
        self.events.iter().any(|event| event.is_set())
    }

    fn set(&self) -> io::Result<()> {
        for event in &self.events {
            event.set()?;
        }
        Ok(())
    }

    fn reason(&self) -> Option<&str> {
        self.events
            .iter()
            .find(|event| event.is_set())
            .and_then(|event| event.reason())
    }
}

pub fn cancel_reason(event: &dyn CancelEvent) -> &str {
    event
        .reason()
        .filter(|s| !s.is_empty())
        .unwrap_or("cron fire ownership was lost")
}

/// A cancelled retry must not consume another repeat slot. Owner comparison
/// happens under the job-store lock in mark_job_run. A removed or re-claimed
/// job still leaves a terminal entry for the original attempt.
pub fn finish_cancelled_run(
    store: &impl super::scheduler_bookkeeping::Bookkeeping,
    ledger: &mut Ledger,
    job: &Value,
    request: &CancelRequest<'_>,
    fire_owner: Option<&str>,
) -> Result<(), String> {
    use super::scheduler_bookkeeping::RunOutcome;
    let id = job["id"].as_str().ok_or("missing job id")?;
    if !request.is_set() {
        return Err("missing operator cancellation marker".into());
    }
    let Some(row) = ledger
        .get_execution(request.id)
        .map_err(|e| e.to_string())?
    else {
        return Err("missing execution".into());
    };
    if row.job_id != id
        || job["execution_id"]
            .as_str()
            .is_some_and(|key| key != request.id)
    {
        return Err("cancellation execution identity mismatch".into());
    }
    if !ledger
        .touch_execution_progress(request.id)
        .map_err(|e| e.to_string())?
    {
        return Ok(());
    }
    let reason = request.reason();
    let snapshot_owner = job["fire_claim"]["by"].as_str();
    let owner_matches = !matches!((fire_owner, snapshot_owner), (Some(a), Some(b)) if a != b);
    if owner_matches && !store.self_removal_delivery_allowed(id) {
        let mut fields = json!({"status":"cancelled"});
        if let Some(owner) = fire_owner.or(snapshot_owner) {
            fields["expected_fire_owner"] = json!(owner);
        }
        if super::unreachable_retry::is_retry_run(job) {
            fields["ladder_rung"] = json!(true);
        }
        let outcome = RunOutcome {
            job: job.clone(),
            success: false,
            error: Some(format!("Cancelled: {reason}")),
            ..RunOutcome::default()
        };
        store.mark_job_run(&outcome, &fields)?;
    }
    ledger
        .finish_execution(request.id, false, Some(reason), None, true)
        .map_err(|e| e.to_string())?;
    Ok(())
}

struct Teardown<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for Teardown<F> {
    fn drop(&mut self) {
        if let Some(teardown) = self.0.take() {
            teardown();
        }
    }
}

/// On ordinary success the caller retains responsibility for teardown after
/// delivery. On error, cancellation or unwind it happens here, exactly once.
pub fn run_job_unless_cancelled<R>(
    run: impl FnOnce() -> Result<R, String>,
    teardown: impl FnOnce(),
    store: &impl super::scheduler_bookkeeping::Bookkeeping,
    ledger: &mut Ledger,
    job: &Value,
    request: &CancelRequest<'_>,
    fire_owner: Option<&str>,
) -> Result<Option<R>, String> {
    let mut cleanup = Teardown(Some(teardown));
    let result = run();
    if request.is_set() {
        drop(cleanup);
        finish_cancelled_run(store, ledger, job, request, fire_owner)?;
        return Ok(None);
    }
    if result.is_ok() {
        cleanup.0 = None;
    }
    result.map(Some)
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
crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        pid,
        status,
    }
}

pub const MARKER_TTL_SECONDS: usize = 24 * 3600;

crate::native::inputs::required! {
    Job {
        id,
    }
    Record {
        id,
    }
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

    struct Profile(PathBuf);
    impl Profile {
        fn new() -> Self {
            use std::hash::{BuildHasher, RandomState};
            let path = std::env::temp_dir().join(format!(
                "amateras-cancel-{:x}",
                RandomState::new().hash_one(0)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn combined_events_preserve_first_active_reason_and_marker_authority() {
        use std::sync::atomic::AtomicBool;
        let home = Profile::new();
        let lost = AtomicBool::new(false);
        let transport = AtomicBool::new(false);
        let marker = CancelRequest::new(&home.0, "attempt");
        let events = CombinedCancelEvent::new(&[Some(&lost), None, Some(&marker)]);
        assert!(!events.is_set());
        assert_eq!(marker.set().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert!(!marker.is_set());
        request_cancel(&home.0, "attempt", Some("operator")).unwrap();
        assert!(events.is_set());
        assert_eq!(cancel_reason(&events), "operator");
        let writable = CombinedCancelEvent::new(&[Some(&lost), Some(&transport)]);
        writable.set().unwrap();
        assert!(lost.is_set() && transport.is_set());
        assert_eq!(cancel_reason(&events), "cron fire ownership was lost");
    }

    #[test]
    fn cancelled_error_tears_down_and_books_without_failure_or_retry_count() {
        use crate::cron::{
            job_definition::JobStore, jobs::CronStore, scheduler_bookkeeping::LocalHost,
        };
        let home = Profile::new();
        let store = CronStore::open(&home.0).unwrap();
        let host = LocalHost {
            store: &store,
            config: &Value::Null,
            backend: &(),
        };
        let mut job = store
            .create_job(&json!({"prompt":"retry","schedule":"in 1h"}))
            .unwrap();
        let id = job["id"].as_str().unwrap().to_owned();
        job["fire_claim"] = json!({"by":"owner"});
        job["failure_streak"] = json!(3);
        store.save_jobs(&[job.clone()]).unwrap();
        let mut ledger = Ledger::open(&home.0).unwrap();
        let key = ledger.create_execution(&id, "direct", None).unwrap().id;
        let request = CancelRequest::new(&home.0, &key);
        let at = "2026-01-01T00:00:00+00:00";
        job["_scheduled_instant"] = json!(crate::cron::occurrences::scheduled_instant(at).unwrap());
        job["unreachable_retry"] = json!({"at":at});
        job["execution_id"] = json!(key);
        let mut cleaned = 0;
        let result = run_job_unless_cancelled(
            || {
                request_cancel(&home.0, &key, Some("cancel retry")).unwrap();
                Err::<(), String>("interrupted".into())
            },
            || cleaned += 1,
            &host,
            &mut ledger,
            &job,
            &request,
            Some("owner"),
        )
        .unwrap();
        assert!(result.is_none());
        assert_eq!(cleaned, 1);
        let stored = store.get_job(&id).unwrap().unwrap();
        assert_eq!(stored["last_status"], "cancelled");
        assert_eq!(stored["failure_streak"], 3);
        assert_eq!(stored["repeat"]["completed"], 0);
        assert!(stored["fire_claim"].is_null());
        assert_eq!(
            ledger.get_execution(&key).unwrap().unwrap().status,
            "cancelled"
        );
    }

    #[test]
    fn old_owner_does_not_cancel_the_new_fire_or_revive_a_removed_job() {
        use crate::cron::{
            job_definition::JobStore, jobs::CronStore, scheduler_bookkeeping::LocalHost,
        };
        let home = Profile::new();
        let store = CronStore::open(&home.0).unwrap();
        let host = LocalHost {
            store: &store,
            config: &Value::Null,
            backend: &(),
        };
        let mut ledger = Ledger::open(&home.0).unwrap();
        let mut job = store
            .create_job(&json!({"prompt":"original","schedule":"in 1h"}))
            .unwrap();
        let id = job["id"].as_str().unwrap().to_owned();
        job["fire_claim"] = json!({"by":"new"});
        store.save_jobs(&[job.clone()]).unwrap();
        job["fire_claim"] = json!({"by":"old"});
        for removed in [false, true] {
            if removed {
                store.remove_job(&id).unwrap();
            }
            let key = ledger.create_execution(&id, "direct", None).unwrap().id;
            let request = CancelRequest::new(&home.0, &key);
            assert!(finish_cancelled_run(&host, &mut ledger, &job, &request, Some("old")).is_err());
            request_cancel(&home.0, &key, None).unwrap();
            finish_cancelled_run(&host, &mut ledger, &job, &request, Some("old")).unwrap();
            assert_eq!(
                ledger.get_execution(&key).unwrap().unwrap().status,
                "cancelled"
            );
            let stored = store.get_job(&id).unwrap();
            if removed {
                assert!(stored.is_none());
            } else {
                let current = stored.unwrap();
                assert_eq!(current["fire_claim"]["by"], "new");
                assert_eq!(current["repeat"]["completed"], 0);
            }
        }
    }
}
