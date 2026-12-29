//! The guard spans session mutation. Revocation never waits for that guard,
//! and cleanup is delayed until an admitted commit leaves the boundary.
use super::conversation_compression_deadline::{monotonic_seconds, CompressionClock, Seconds};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    Arc, Mutex, MutexGuard, TryLockError,
};

pub type Release = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Cleanup {
    release: Option<Release>,
    requested: bool,
    retain: bool,
}

#[derive(Default)]
struct Deadlines {
    armed: Option<f64>,
    hard: Option<f64>,
}
impl Deadlines {
    fn arm(&mut self, end: f64) {
        self.armed = Some(self.hard.map_or(end, |limit| end.min(limit)));
    }
}

pub struct CompressionCommitFence {
    pub clock: CompressionClock,
    boundary: Mutex<()>,
    started: AtomicBool,
    active: AtomicBool,
    cancelled: AtomicBool,
    revoked: AtomicBool,
    watermark: AtomicBool,
    progress: AtomicBool,
    last_progress: AtomicU64,
    deadlines: Mutex<Deadlines>,
    cleanup: Mutex<Cleanup>,
}

#[must_use = "Keep this guard alive for the entire mutation or lock setup"]
pub struct Boundary<'a> {
    fence: &'a CompressionCommitFence,
    guard: Option<MutexGuard<'a, ()>>,
    commit: bool,
}

impl Drop for Boundary<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.fence.revoked.store(true, SeqCst);
        }
        if self.commit {
            self.fence.active.store(false, SeqCst);
        }
        drop(self.guard.take());
        if self.fence.revoked.load(SeqCst) {
            self.fence.release_cancelled_compression_lock();
        }
    }
}

impl CompressionCommitFence {
    pub fn new(total: Option<f64>) -> Result<Self, &'static str> {
        Self::with_monotonic(total, Arc::new(monotonic_seconds))
    }

    pub fn with_monotonic(total: Option<f64>, monotonic: Seconds) -> Result<Self, &'static str> {
        let last_progress = AtomicU64::new(monotonic().to_bits());
        let fence = Self {
            clock: CompressionClock::new(monotonic),
            boundary: Mutex::new(()),
            started: false.into(),
            active: false.into(),
            cancelled: false.into(),
            revoked: false.into(),
            watermark: false.into(),
            progress: false.into(),
            last_progress,
            deadlines: Default::default(),
            cleanup: Default::default(),
        };
        if let Some(seconds) = total {
            fence.set_total_ceiling_seconds(seconds)?;
        }
        Ok(fence)
    }

    // Short administrative sections can also race a host unwind. The same
    // guard delivers deferred cleanup on the way out of every such section.
    fn administrative<'a>(&'a self, guard: MutexGuard<'a, ()>) -> Boundary<'a> {
        Boundary {
            fence: self,
            guard: Some(guard),
            commit: false,
        }
    }

    fn now(&self) -> f64 {
        (self.clock.monotonic)()
    }

    pub fn set_total_ceiling_seconds(&self, seconds: f64) -> Result<(), &'static str> {
        if seconds <= 0. || !seconds.is_finite() {
            return Err("total compression ceiling must be positive");
        }
        self.deadlines.lock().unwrap().arm(self.now() + seconds);
        Ok(())
    }

    pub fn set_precommit_deadline_monotonic(&self, deadline: f64) -> Result<(), &'static str> {
        if deadline <= 0. || !deadline.is_finite() {
            return Err("compression deadline must be positive");
        }
        self.deadlines.lock().unwrap().arm(deadline);
        Ok(())
    }

    pub fn cap_deadline_monotonic(&self, hard: Option<f64>) {
        let lock = self.boundary.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = self.administrative(lock);
        let mut deadlines = self.deadlines.lock().unwrap();
        deadlines.hard = hard;
        if let Some(end) = deadlines.armed {
            deadlines.arm(end);
        }
    }

    pub fn extend_deadline(&self, seconds: f64) -> bool {
        if seconds <= 0. || !seconds.is_finite() {
            return false;
        }
        let Ok(lock) = self.boundary.try_lock() else {
            return false;
        };
        let _guard = self.administrative(lock);
        if self.is_cancelled() {
            return false;
        }
        let mut deadlines = self.deadlines.lock().unwrap();
        let Some(end) = deadlines.armed else {
            return false;
        };
        if !(end + seconds).is_finite() {
            return false;
        }
        deadlines.arm(end + seconds);
        true
    }

    pub fn touch_progress(&self) {
        self.last_progress
            .store((self.now() - self.clock.credit()).to_bits(), SeqCst);
        self.progress.store(true, SeqCst);
    }
    pub fn progress_observed(&self) -> bool {
        self.progress.load(SeqCst)
    }
    pub fn seconds_since_progress(&self) -> f64 {
        (self.now() - self.clock.credit() - f64::from_bits(self.last_progress.load(SeqCst))).max(0.)
    }
    pub fn deadline_monotonic(&self) -> Option<f64> {
        let armed = self.deadlines.lock().unwrap().armed;
        armed.map(|end| end + self.clock.credit())
    }
    pub fn deadline_exceeded(&self) -> bool {
        self.deadline_monotonic()
            .is_some_and(|end| self.now() >= end)
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(SeqCst) || self.revoked.load(SeqCst) || self.deadline_exceeded()
    }

    fn cancel_locked(&self) -> bool {
        let won = !self.started.load(SeqCst);
        if won {
            self.cancelled.store(true, SeqCst);
        }
        won
    }
    pub fn cancel_before_commit(&self, event: Option<&AtomicBool>) -> bool {
        let lock = self.boundary.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = self.administrative(lock);
        let won = self.cancel_locked();
        if let Some(event) = event {
            event.store(true, SeqCst)
        }
        won
    }
    pub fn try_cancel_before_commit(&self) -> Option<bool> {
        let lock = match self.boundary.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return None,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
        };
        let _guard = self.administrative(lock);
        Some(self.cancel_locked())
    }

    fn enter(&self, commit: bool, event: Option<&AtomicBool>) -> Option<Boundary<'_>> {
        let guard = self.boundary.lock().unwrap_or_else(|error| {
            self.revoked.store(true, SeqCst);
            error.into_inner()
        });
        if self.is_cancelled() || event.is_some_and(|flag| flag.load(SeqCst)) {
            if commit {
                self.cancelled.store(true, SeqCst)
            }
            drop(guard);
            if self.revoked.load(SeqCst) {
                self.release_cancelled_compression_lock()
            }
            return None;
        }
        if commit {
            self.started.store(true, SeqCst);
            self.active.store(true, SeqCst);
        }
        Some(Boundary {
            fence: self,
            guard: Some(guard),
            commit,
        })
    }

    pub fn begin_commit(&self, event: Option<&AtomicBool>) -> Option<Boundary<'_>> {
        self.enter(true, event)
    }
    pub fn begin_lock_setup(&self) -> Option<Boundary<'_>> {
        self.enter(false, None)
    }
    pub fn commit_in_flight(&self) -> bool {
        self.active.load(SeqCst)
    }
    pub fn mark_commit_watermark_fenced(&self) {
        self.watermark.store(true, SeqCst);
    }
    pub fn commit_watermark_fenced(&self) -> bool {
        self.watermark.load(SeqCst)
    }

    pub fn retain_compression_lock_until_worker_done(&self) {
        self.cleanup.lock().unwrap().retain = true;
    }
    pub fn allow_cancelled_lock_release(&self) {
        self.cleanup.lock().unwrap().retain = false;
    }
    pub fn revoke_commit_admission(&self) {
        self.revoked.store(true, SeqCst);
        match self.boundary.try_lock() {
            Ok(guard) => drop(guard),
            Err(TryLockError::Poisoned(error)) => drop(error.into_inner()),
            Err(TryLockError::WouldBlock) => return,
        }
        self.release_cancelled_compression_lock();
    }

    pub fn register_cancelled_lock_release(&self, release: Release) -> bool {
        let requested = {
            let mut state = self.cleanup.lock().unwrap();
            state.release = Some(release.clone());
            state.requested
        };
        if requested {
            release();
        }
        requested
    }
    pub fn clear_cancelled_lock_release(&self, release: &Release) {
        let mut state = self.cleanup.lock().unwrap();
        if state
            .release
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, release))
        {
            state.release = None;
        }
    }
    pub fn release_cancelled_compression_lock(&self) {
        let action = {
            let mut state = self.cleanup.lock().unwrap();
            if state.retain {
                return;
            }
            state.requested = true;
            state.release.clone()
        };
        if let Some(release) = action {
            release()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn deadline_is_capped_and_expiry_cannot_be_extended() {
        let time = Arc::new(AtomicU64::new(1));
        let t = time.clone();
        let fence = CompressionCommitFence::with_monotonic(
            Some(5.),
            Arc::new(move || t.load(SeqCst) as f64),
        )
        .unwrap();
        fence.cap_deadline_monotonic(Some(8.));
        assert!(fence.extend_deadline(100.));
        assert_eq!(fence.deadline_monotonic(), Some(8.));
        fence.touch_progress();
        time.store(8, SeqCst);
        assert_eq!(fence.seconds_since_progress(), 7.);
        assert!(fence.progress_observed());
        assert!(!fence.extend_deadline(1.));
        assert!(fence.begin_commit(None).is_none());
    }

    #[test]
    fn revoke_defers_release_until_commit_guard_leaves() {
        let fence = CompressionCommitFence::new(None).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        fence.register_cancelled_lock_release(Arc::new(move || {
            count.fetch_add(1, SeqCst);
        }));
        let guard = fence.begin_commit(None).unwrap();
        assert!(fence.commit_in_flight());
        assert_eq!(fence.try_cancel_before_commit(), None);
        fence.revoke_commit_admission();
        assert_eq!(calls.load(SeqCst), 0);
        drop(guard);
        assert_eq!(calls.load(SeqCst), 1);
        assert!(!fence.cancel_before_commit(None));
        assert!(!fence.commit_in_flight());
    }

    #[test]
    fn early_cancel_reaches_late_hook_and_does_not_clear_a_successor() {
        let fence = CompressionCommitFence::new(None).unwrap();
        let signal = AtomicBool::new(false);
        assert!(fence.cancel_before_commit(Some(&signal)));
        assert!(signal.load(SeqCst));
        assert!(fence.begin_commit(None).is_none());
        fence.release_cancelled_compression_lock();
        let calls = Arc::new(AtomicUsize::new(0));
        let first: Release = Arc::new(|| {});
        assert!(fence.register_cancelled_lock_release(first.clone()));
        let count = calls.clone();
        fence.register_cancelled_lock_release(Arc::new(move || {
            count.fetch_add(1, SeqCst);
        }));
        fence.clear_cancelled_lock_release(&first);
        fence.retain_compression_lock_until_worker_done();
        fence.release_cancelled_compression_lock();
        assert_eq!(calls.load(SeqCst), 1);
        fence.allow_cancelled_lock_release();
        fence.release_cancelled_compression_lock();
        assert_eq!(calls.load(SeqCst), 2);
    }

    #[test]
    fn cancellation_waits_for_an_admitted_worker_to_publish() {
        use std::sync::mpsc;
        let fence = Arc::new(CompressionCommitFence::new(None).unwrap());
        let worker = fence.clone();
        let (entered, observe) = mpsc::channel();
        let (leave, wait) = mpsc::channel();
        let persisted = Arc::new(AtomicBool::new(false));
        let wrote = persisted.clone();
        let handle = std::thread::spawn(move || {
            let _commit = worker.begin_commit(None).unwrap();
            entered.send(()).unwrap();
            wait.recv().unwrap();
            wrote.store(true, SeqCst);
        });
        observe.recv().unwrap();
        assert!(fence.commit_in_flight());
        assert_eq!(fence.try_cancel_before_commit(), None);
        assert!(!fence.extend_deadline(5.));
        let event = AtomicBool::new(false);
        leave.send(()).unwrap();
        assert!(!fence.cancel_before_commit(Some(&event)));
        assert!(persisted.load(SeqCst));
        assert!(event.load(SeqCst));
        handle.join().unwrap();
    }

    #[test]
    fn setup_protects_late_publication_from_concurrent_revocation() {
        let fence = Arc::new(CompressionCommitFence::new(None).unwrap());
        let setup = fence.begin_lock_setup().unwrap();
        let host = fence.clone();
        std::thread::spawn(move || host.revoke_commit_admission())
            .join()
            .unwrap();
        let released = Arc::new(AtomicBool::new(false));
        let signal = released.clone();
        let callback: Release = Arc::new(move || signal.store(true, SeqCst));
        assert!(!fence.register_cancelled_lock_release(callback.clone()));
        assert!(!released.load(SeqCst));
        drop(setup);
        assert!(released.load(SeqCst));
        fence.clear_cancelled_lock_release(&callback);
        assert!(fence.begin_commit(None).is_none());
        assert!(fence.begin_lock_setup().is_none());
    }

    #[test]
    fn hard_interrupt_is_latched_even_after_the_event_clears() {
        let fence = CompressionCommitFence::new(None).unwrap();
        let event = AtomicBool::new(true);
        assert!(fence.begin_commit(Some(&event)).is_none());
        event.store(false, SeqCst);
        assert!(fence.is_cancelled());
        assert!(fence.begin_commit(None).is_none());
        assert_eq!(fence.try_cancel_before_commit(), Some(true));
    }

    #[test]
    fn deadline_cap_applies_to_retry_rearming_and_to_progress() {
        let fence = CompressionCommitFence::with_monotonic(None, Arc::new(|| 10.)).unwrap();
        assert!(!fence.extend_deadline(2.));
        fence.cap_deadline_monotonic(Some(25.));
        fence.set_total_ceiling_seconds(30.).unwrap();
        assert_eq!(fence.deadline_monotonic(), Some(25.));
        fence.set_precommit_deadline_monotonic(22.).unwrap();
        assert!(fence.extend_deadline(9.));
        assert_eq!(fence.deadline_monotonic(), Some(25.));
        assert!(fence.set_precommit_deadline_monotonic(0.).is_err());
        assert!(fence.set_total_ceiling_seconds(-2.).is_err());
        assert!(!fence.commit_watermark_fenced());
        fence.mark_commit_watermark_fenced();
        assert!(fence.commit_watermark_fenced());
    }
}
