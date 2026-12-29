//! Heartbeats and holder-qualified lease renewal. No database handle or
//! provider is selected implicitly. The host injects the coordination API.
use super::{
    compression_lock_attestation::{self as proof, LeaseBound},
    conversation_compression_fence::{CompressionCommitFence, Release},
    conversation_compression_store::{active_watermark, ConversationReader},
};
use std::{
    io,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

pub const COMPACTION_STATUS_MARKER: &str = "Compacting context";
pub const COMPACTION_HEARTBEAT_STATUS: &str =
    "🗜️ Compacting context — still summarizing earlier conversation so I can continue...";

pub trait Activity: Send + Sync {
    fn last_provenance(&self) -> String;
    fn touch(&self, desc: &str, provenance: &str, force_persist: bool, persist: bool);
    fn emit_status(&self, status: &str);
}

pub trait LockApi: Send + Sync {
    /// Supply the same session store that owns the compression lock. A
    /// legacy backend without row IDs cannot attest concurrent append safety.
    fn conversation_reader(&self) -> Option<&dyn ConversationReader> {
        None
    }
    fn try_acquire_compression_lock(
        &self,
        sid: &str,
        holder: &str,
        ttl: f64,
    ) -> Result<bool, String>;
    fn refresh_compression_lock(&self, sid: &str, holder: &str, ttl: f64) -> Result<bool, String>;
    fn release_compression_lock(&self, sid: &str, holder: &str) -> Result<(), String>;
}

pub fn resolve_lock_api(
    db: Option<Arc<dyn LockApi>>,
    store: Option<Arc<dyn LockApi>>,
) -> Option<Arc<dyn LockApi>> {
    db.map(|db| store.unwrap_or(db))
}

pub trait Lifecycle: Send + Sync {
    fn status_emitted(&self) -> bool;
    fn complete(&self);
    /// Compare and clear atomically. A new holder must survive predecessor cleanup.
    fn clear_holder_if_current(&self, holder: &str);
}

struct Periodic {
    stop: mpsc::Sender<()>,
    finished: mpsc::Receiver<()>,
    thread_id: thread::ThreadId,
}

impl Periodic {
    fn start(
        name: &str,
        interval: f64,
        immediate: bool,
        mut tick: impl FnMut() -> bool + Send + 'static,
    ) -> io::Result<Self> {
        let every =
            Duration::try_from_secs_f64(interval).map_err(|_| io::ErrorKind::InvalidInput)?;
        let (stop, rx) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let worker = thread::Builder::new().name(name.into()).spawn(move || {
            let mut first = immediate;
            loop {
                if first {
                    first = false;
                    if !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                        break;
                    }
                } else if !matches!(rx.recv_timeout(every), Err(mpsc::RecvTimeoutError::Timeout)) {
                    break;
                }
                if !tick() {
                    break;
                }
            }
            let _ = done.send(());
        })?;
        Ok(Self {
            stop,
            finished,
            thread_id: worker.thread().id(),
        })
    }
}

impl Drop for Periodic {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if self.thread_id != thread::current().id() {
            let _ = self.finished.recv_timeout(Duration::from_secs(1));
        }
    }
}

struct Pulse {
    agent: Arc<dyn Activity>,
    fence: Option<Arc<CompressionCommitFence>>,
    suppressed: AtomicBool,
    persist: bool,
}

impl Pulse {
    fn touch(&self, desc: &str, initial: bool, force: bool) -> bool {
        if !initial {
            if self.suppressed.load(SeqCst) {
                return false;
            }
            let terminal = || {
                matches!(
                    self.agent.last_provenance().trim(),
                    "agent.compression_timeout" | "agent.compression_cooldown"
                )
            };
            if self.fence.as_ref().is_some_and(|f| f.is_cancelled())
                || catch_unwind(AssertUnwindSafe(terminal)).unwrap_or(true)
            {
                self.suppressed.store(true, SeqCst);
                return false;
            }
        }
        let _ = catch_unwind(AssertUnwindSafe(|| {
            self.agent
                .touch(desc, "agent.compression", force, self.persist)
        }));
        true
    }
}

pub struct CompressionActivityHeartbeat {
    pulse: Arc<Pulse>,
    worker: Option<Periodic>,
}

impl CompressionActivityHeartbeat {
    pub fn start(
        agent: Arc<dyn Activity>,
        interval_seconds: Option<f64>,
        emit_client_status: bool,
        fence: Option<Arc<CompressionCommitFence>>,
        persist_activity: bool,
    ) -> io::Result<Self> {
        let interval = interval_seconds
            .filter(|s| s.is_finite() && *s != 0.)
            .unwrap_or(60.)
            .max(0.1);
        let pulse = Arc::new(Pulse {
            agent,
            fence,
            suppressed: false.into(),
            persist: persist_activity,
        });
        pulse.touch("context compression started", true, false);
        let state = pulse.clone();
        let worker = Periodic::start(
            "compression-activity-heartbeat",
            interval,
            false,
            move || {
                if !state.touch("context compression in progress", false, false) {
                    return false;
                }
                if emit_client_status {
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        state.agent.emit_status(COMPACTION_HEARTBEAT_STATUS)
                    }));
                }
                true
            },
        )?;
        Ok(Self {
            pulse,
            worker: Some(worker),
        })
    }

    pub fn stop(&mut self, description: Option<&str>) {
        if let Some(worker) = self.worker.take() {
            drop(worker);
            self.pulse.touch(
                description.unwrap_or("context compression completed"),
                false,
                true,
            );
        }
    }
}
impl Drop for CompressionActivityHeartbeat {
    fn drop(&mut self) {
        self.stop(None);
    }
}

pub struct CompressionLockLeaseRefresher(Periodic);
impl CompressionLockLeaseRefresher {
    pub fn start(
        db: Arc<dyn LockApi>,
        sid: String,
        holder: String,
        ttl: f64,
        interval: Option<f64>,
    ) -> io::Result<Self> {
        if !ttl.is_finite() || ttl <= 0. {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let interval = interval
            .filter(|n| n.is_finite())
            .unwrap_or_else(|| (ttl / 2.).clamp(1., 60.))
            .max(0.1);
        let limit = ((ttl / interval) as u64).max(1);
        let mut failed = 0u64;
        Periodic::start("compression-lock-refresh", interval, true, move || {
            let refreshed = catch_unwind(AssertUnwindSafe(|| {
                db.refresh_compression_lock(&sid, &holder, ttl)
            }))
            .is_ok_and(|result| result.unwrap_or(false));
            failed = if refreshed {
                0
            } else {
                failed.saturating_add(1)
            };
            failed < limit
        })
        .map(Self)
    }

    pub fn stop(self) {
        drop(self.0)
    }
}

#[derive(Default)]
struct ReleaseState {
    released: bool,
    refresher: Option<CompressionLockLeaseRefresher>,
}

struct Holder {
    db: Option<Arc<dyn LockApi>>,
    lifecycle: Arc<dyn Lifecycle>,
    sid: String,
    holder: Option<String>,
    state: Mutex<ReleaseState>,
}

impl Holder {
    fn release(&self) {
        let worker = {
            let mut state = self.state.lock().unwrap();
            if state.released {
                return;
            }
            state.released = true;
            if let Some(holder) = &self.holder {
                proof::withdraw(holder);
            }
            state.refresher.take()
        };
        let Some(holder) = &self.holder else { return };
        let _ = catch_unwind(AssertUnwindSafe(|| {
            self.lifecycle.clear_holder_if_current(holder)
        }));
        drop(worker);
        if let Some(db) = &self.db {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                db.release_compression_lock(&self.sid, holder)
            }));
        }
    }
}

pub struct CompressionLease {
    inner: Arc<Holder>,
    ttl: f64,
    refresh_interval: Option<f64>,
    fence: Option<Arc<CompressionCommitFence>>,
    release_callback: Release,
    bound: Option<LeaseBound>,
    completed: bool,
    pub watermark: Option<i64>,
    pub covered_ids: Option<Vec<i64>>,
}

impl CompressionLease {
    /// None means admission was denied. An absent API is the explicitly
    /// unlocked mode. The setup guard spans acquisition and callback publication.
    pub fn acquire(
        db: Option<Arc<dyn LockApi>>,
        sid: &str,
        holder: &str,
        ttl: f64,
        refresh_interval: Option<f64>,
        fence: Option<Arc<CompressionCommitFence>>,
        lifecycle: Arc<dyn Lifecycle>,
    ) -> Result<Option<Self>, String> {
        let setup = if let Some(f) = &fence {
            let Some(guard) = f.begin_lock_setup() else {
                return Ok(None);
            };
            Some(guard)
        } else {
            None
        };
        let bound = if let Some(api) = &db {
            if sid.is_empty() || holder.is_empty() || !ttl.is_finite() || ttl <= 0. {
                return Err("invalid compression lease".into());
            }
            let bound = proof::lease_bound(ttl);
            match api.try_acquire_compression_lock(sid, holder, ttl) {
                Ok(true) => {}
                Ok(false) => return Ok(None),
                Err(error) => {
                    // A failed response may follow a durable write. Never
                    // release a replacement holder or swallow the claim error.
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        api.release_compression_lock(sid, holder)
                    }));
                    return Err(error);
                }
            }
            Some(bound)
        } else {
            None
        };
        let watermark = db
            .as_ref()
            .and_then(|api| api.conversation_reader())
            .and_then(|reader| active_watermark(reader, sid).ok());
        if let (Some(_), Some(commit)) = (watermark, &fence) {
            commit.mark_commit_watermark_fenced();
        }
        let inner = Arc::new(Holder {
            holder: db.as_ref().map(|_| holder.to_owned()),
            db,
            lifecycle,
            sid: sid.into(),
            state: Default::default(),
        });
        let weak = Arc::downgrade(&inner);
        let release_callback: Release = Arc::new(move || {
            if let Some(owner) = weak.upgrade() {
                owner.release();
            }
        });
        let early = fence
            .as_ref()
            .is_some_and(|f| f.register_cancelled_lock_release(release_callback.clone()));
        drop(setup);
        let lease = Self {
            inner,
            ttl,
            refresh_interval,
            fence,
            release_callback,
            bound,
            completed: false,
            watermark,
            covered_ids: None,
        };
        if early || lease.fence.as_ref().is_some_and(|f| f.is_cancelled()) {
            return Ok(None);
        }
        Ok(Some(lease))
    }

    pub fn holder(&self) -> Option<&str> {
        self.inner.holder.as_deref()
    }
    pub fn session_id(&self) -> &str {
        &self.inner.sid
    }
    pub fn status_emitted(&self) -> bool {
        self.inner.lifecycle.status_emitted()
    }

    /// The detached routing snapshot must not keep the lease alive.
    pub fn deferred_session(&self) -> Option<proof::DeferredSession> {
        let weak = Arc::downgrade(&self.inner);
        Some(proof::DeferredSession {
            session_id: self.session_id().to_owned(),
            holder: self.holder()?.to_owned(),
            active: Arc::new(move || {
                weak.upgrade()
                    .is_some_and(|inner| !inner.state.lock().unwrap().released)
            }),
        })
    }

    pub fn start_refresher(&self) -> io::Result<()> {
        let (Some(db), Some(holder)) = (&self.inner.db, self.holder()) else {
            return Ok(());
        };
        let mut state = self.inner.state.lock().unwrap();
        if !state.released && state.refresher.is_none() {
            state.refresher = Some(CompressionLockLeaseRefresher::start(
                db.clone(),
                self.inner.sid.clone(),
                holder.into(),
                self.ttl,
                self.refresh_interval,
            )?);
        }
        Ok(())
    }

    /// Call only for in-place mode after obtaining its immutable watermark.
    pub fn attest_in_place_fenced(&self) {
        let state = self.inner.state.lock().unwrap();
        if !state.released && self.watermark.is_some() {
            if let Some(fence) = &self.fence {
                fence.mark_commit_watermark_fenced();
            }
            if let (Some(holder), Some(bound)) = (self.holder(), self.bound) {
                proof::attest_in_place_fenced(holder, bound);
            }
        }
    }

    pub fn release_holder_only(&self) {
        self.inner.release();
    }

    pub fn release(&mut self) {
        if self.completed {
            return;
        }
        self.completed = true;
        let result = catch_unwind(AssertUnwindSafe(|| self.inner.lifecycle.complete()));
        self.release_holder_only();
        if let Some(fence) = &self.fence {
            fence.clear_cancelled_lock_release(&self.release_callback);
        }
        if let Err(payload) = result {
            if !thread::panicking() {
                std::panic::resume_unwind(payload)
            }
        }
    }
}

impl Drop for CompressionLease {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct Host {
        current: Mutex<String>,
        read_rows: AtomicBool,
        fail_claim: AtomicBool,
        releases: AtomicUsize,
        completions: AtomicUsize,
        touched: AtomicUsize,
        terminal: AtomicBool,
        refreshed: Mutex<Option<mpsc::Sender<String>>>,
    }
    impl Activity for Host {
        fn last_provenance(&self) -> String {
            if self.terminal.load(SeqCst) {
                "agent.compression_timeout".into()
            } else {
                String::new()
            }
        }
        fn touch(&self, _: &str, provenance: &str, _: bool, _: bool) {
            assert_eq!(provenance, "agent.compression");
            self.touched.fetch_add(1, SeqCst);
        }
        fn emit_status(&self, _: &str) {}
    }
    impl Lifecycle for Host {
        fn status_emitted(&self) -> bool {
            true
        }
        fn complete(&self) {
            self.completions.fetch_add(1, SeqCst);
        }
        fn clear_holder_if_current(&self, holder: &str) {
            let mut current = self.current.lock().unwrap();
            if current.as_str() == holder {
                current.clear();
            }
        }
    }
    impl ConversationReader for Host {
        fn active_watermark(&self, _: &str) -> Result<Option<i64>, String> {
            Ok(Some(42))
        }
        fn read_conversation(&self, _: &str, _: bool) -> Result<Vec<serde_json::Value>, String> {
            Ok(Vec::new())
        }
    }
    impl LockApi for Host {
        fn conversation_reader(&self) -> Option<&dyn ConversationReader> {
            if self.read_rows.load(SeqCst) {
                Some(self)
            } else {
                None
            }
        }
        fn try_acquire_compression_lock(
            &self,
            _: &str,
            holder: &str,
            _: f64,
        ) -> Result<bool, String> {
            if self.fail_claim.load(SeqCst) {
                return Err("claim failed".into());
            }
            *self.current.lock().unwrap() = holder.into();
            Ok(true)
        }
        fn refresh_compression_lock(&self, _: &str, holder: &str, _: f64) -> Result<bool, String> {
            if let Some(tx) = self.refreshed.lock().unwrap().take() {
                let _ = tx.send(holder.into());
            }
            Ok(true)
        }
        fn release_compression_lock(&self, _: &str, _: &str) -> Result<(), String> {
            self.releases.fetch_add(1, SeqCst);
            Ok(())
        }
    }

    #[test]
    fn watermark_and_cleanup_are_holder_qualified() {
        let db = Arc::new(Host::default());
        let fence = Arc::new(CompressionCommitFence::new(None).unwrap());
        let mut lease = CompressionLease::acquire(
            Some(db.clone()),
            "session",
            "lease-test",
            60.,
            None,
            Some(fence.clone()),
            db.clone(),
        )
        .unwrap()
        .unwrap();
        lease.attest_in_place_fenced();
        assert!(!proof::is_in_place_fenced("lease-test"));
        lease.watermark = Some(0);
        lease.attest_in_place_fenced();
        assert!(proof::is_in_place_fenced("lease-test"));
        *db.current.lock().unwrap() = "replacement".into();
        fence.revoke_commit_admission();
        assert!(!proof::is_in_place_fenced("lease-test"));
        assert_eq!(db.current.lock().unwrap().as_str(), "replacement");
        assert_eq!(db.completions.load(SeqCst), 0);
        lease.release();
        drop(lease);
        assert_eq!(db.completions.load(SeqCst), 1);
        assert_eq!(db.releases.load(SeqCst), 1);
    }

    #[test]
    fn immediate_refresh_and_no_restart_after_early_release() {
        let db = Arc::new(Host::default());
        let (tx, rx) = mpsc::channel();
        *db.refreshed.lock().unwrap() = Some(tx);
        let lease = CompressionLease::acquire(
            Some(db.clone()),
            "s",
            "refresh-test",
            120.,
            None,
            None,
            db.clone(),
        )
        .unwrap()
        .unwrap();
        lease.start_refresher().unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            "refresh-test"
        );
        lease.release_holder_only();
        lease.start_refresher().unwrap();
        assert!(lease.inner.state.lock().unwrap().refresher.is_none());
    }

    #[test]
    fn terminal_activity_and_cancellation_suppress_final_touch() {
        for cancelled in [false, true] {
            let db = Arc::new(Host::default());
            let fence = Arc::new(CompressionCommitFence::new(None).unwrap());
            let pulse = CompressionActivityHeartbeat::start(
                db.clone(),
                None,
                false,
                Some(fence.clone()),
                true,
            )
            .unwrap();
            if cancelled {
                fence.cancel_before_commit(None);
            } else {
                db.terminal.store(true, SeqCst);
            }
            drop(pulse);
            assert_eq!(db.touched.load(SeqCst), 1);
        }
    }

    #[test]
    fn cleanup_requested_before_acquisition_is_not_lost() {
        let db = Arc::new(Host::default());
        let fence = Arc::new(CompressionCommitFence::new(None).unwrap());
        fence.release_cancelled_compression_lock();
        let lease = CompressionLease::acquire(
            Some(db.clone()),
            "s",
            "late-test",
            5.,
            None,
            Some(fence),
            db.clone(),
        )
        .unwrap();
        assert!(lease.is_none());
        assert_eq!(db.releases.load(SeqCst), 1);
    }

    #[test]
    fn watermark_capture_marks_fence_before_attestation_and_scope_expires() {
        let db = Arc::new(Host::default());
        db.read_rows.store(true, SeqCst);
        let fence = Arc::new(CompressionCommitFence::new(None).unwrap());
        let mut lease = CompressionLease::acquire(
            Some(db.clone()),
            "test-session",
            "capture-lease",
            60.,
            None,
            Some(fence.clone()),
            db.clone(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(lease.watermark, Some(42));
        assert!(fence.commit_watermark_fenced());
        assert!(!proof::is_in_place_fenced("capture-lease"));
        lease.attest_in_place_fenced();
        let snapshot = lease.deferred_session();
        proof::with_deferred_session(snapshot, || {
            assert_eq!(
                proof::active_deferred_holder("test-session").as_deref(),
                Some("capture-lease")
            );
            assert!(proof::is_in_place_fenced("capture-lease"));
            lease.release();
            assert!(!proof::is_in_place_fenced("capture-lease"));
            assert!(proof::active_deferred_holder("test-session").is_none());
        });
    }

    #[test]
    fn failed_acquire_releases_only_its_own_holder() {
        let db = Arc::new(Host::default());
        db.fail_claim.store(true, SeqCst);
        let fence = Arc::new(CompressionCommitFence::new(None).unwrap());
        let result = CompressionLease::acquire(
            Some(db.clone()),
            "s",
            "failed-claim",
            60.,
            None,
            Some(fence.clone()),
            db.clone(),
        );
        assert!(result.is_err());
        assert_eq!(db.releases.load(SeqCst), 1);
        assert!(fence.begin_lock_setup().is_some());
        assert!(!proof::is_in_place_fenced("failed-claim"));
    }
}
