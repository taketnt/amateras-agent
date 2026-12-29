//! Process-local evidence that a watermark-bounded, in-place compression
//! cannot lose later appends. Renewal never extends the original evidence.
use super::conversation_compression_deadline::monotonic_seconds;
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub struct DeferredSession {
    pub session_id: String,
    pub holder: String,
    pub active: Arc<dyn Fn() -> bool + Send + Sync>,
}

thread_local! {
    static DEFERRED: RefCell<Option<DeferredSession>> = const { RefCell::new(None) };
}

pub fn deferred_session() -> Option<DeferredSession> {
    DEFERRED.with(|slot| slot.borrow().clone())
}

/// A captured routing snapshot can survive the worker that created it.
/// Only the live holder for this exact session can block an append.
pub fn active_deferred_holder(session_id: &str) -> Option<String> {
    let snapshot = deferred_session()?;
    (snapshot.session_id == session_id && (snapshot.active)()).then_some(snapshot.holder)
}

/// Carry a cloned session explicitly when moving work to another thread.
pub fn with_deferred_session<R>(session: Option<DeferredSession>, run: impl FnOnce() -> R) -> R {
    struct Restore(Option<DeferredSession>);
    impl Drop for Restore {
        fn drop(&mut self) {
            DEFERRED.replace(self.0.take());
        }
    }
    let _restore = Restore(DEFERRED.replace(session));
    run()
}

#[derive(Clone, Copy, Debug)]
pub struct LeaseBound {
    pub wall: f64,
    pub monotonic: f64,
}

impl LeaseBound {
    fn live(self, wall: f64, mono: f64) -> bool {
        wall < self.wall && mono < self.monotonic
    }
}

fn wall_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub fn lease_bound(ttl_seconds: f64) -> LeaseBound {
    LeaseBound {
        wall: wall_seconds() + ttl_seconds,
        monotonic: monotonic_seconds() + ttl_seconds,
    }
}

fn holders() -> &'static Mutex<HashMap<String, LeaseBound>> {
    static HOLDERS: OnceLock<Mutex<HashMap<String, LeaseBound>>> = OnceLock::new();
    HOLDERS.get_or_init(Default::default)
}

pub fn attest_in_place_fenced(holder: &str, bound: LeaseBound) {
    let mut entries = holders().lock().unwrap();
    if holder.is_empty() || !bound.wall.is_finite() || !bound.monotonic.is_finite() {
        entries.remove(holder);
        return;
    }
    entries.insert(holder.to_owned(), bound);
}

pub fn withdraw(holder: &str) {
    holders().lock().unwrap().remove(holder);
}

pub fn is_in_place_fenced(holder: &str) -> bool {
    holders()
        .lock()
        .unwrap()
        .get(holder)
        .is_some_and(|bound| bound.live(wall_seconds(), monotonic_seconds()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_clocks_and_the_exact_holder_are_required() {
        let bound = LeaseBound {
            wall: 10.,
            monotonic: 50.,
        };
        assert!(bound.live(9., 49.));
        assert!(!bound.live(10., 49.));
        assert!(!bound.live(1., 50.));
        attest_in_place_fenced("attestation-a", lease_bound(60.));
        assert!(!is_in_place_fenced("attestation-b"));
        assert!(is_in_place_fenced("attestation-a"));
        withdraw("attestation-a");
        assert!(!is_in_place_fenced("attestation-a"));
    }

    #[test]
    fn deferred_scope_restores_outer_session() {
        let session = DeferredSession {
            session_id: "s".into(),
            holder: "h".into(),
            active: Arc::new(|| true),
        };
        with_deferred_session(Some(session), || {
            with_deferred_session(None, || assert!(deferred_session().is_none()));
            assert!((deferred_session().unwrap().active)());
        });
        assert!(deferred_session().is_none());
    }

    #[test]
    fn either_elapsed_bound_invalidates_an_existing_attestation() {
        let holder = "attestation-expiry";
        for wall_expired in [true, false] {
            let mut bound = lease_bound(60.);
            attest_in_place_fenced(holder, bound);
            assert!(is_in_place_fenced(holder));
            if wall_expired {
                bound.wall = wall_seconds() - 1.;
            } else {
                bound.monotonic = monotonic_seconds() - 1.;
            }
            attest_in_place_fenced(holder, bound);
            assert!(!is_in_place_fenced(holder));
        }
        withdraw(holder);
    }

    #[test]
    fn nested_unwind_restores_detached_context_and_rechecks_liveness() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let active = Arc::new(AtomicBool::new(true));
        let flag = active.clone();
        let session = DeferredSession {
            session_id: "original".into(),
            holder: "attempt".into(),
            active: Arc::new(move || flag.load(SeqCst)),
        };
        with_deferred_session(Some(session), || {
            assert!(std::panic::catch_unwind(|| {
                with_deferred_session(None, || panic!("unwind"));
            })
            .is_err());
            assert_eq!(
                active_deferred_holder("original").as_deref(),
                Some("attempt")
            );
            assert!(active_deferred_holder("other").is_none());
            active.store(false, SeqCst);
            assert!(active_deferred_holder("original").is_none());
            assert_eq!(deferred_session().unwrap().session_id, "original");
        });
        assert!(deferred_session().is_none());
    }
}
