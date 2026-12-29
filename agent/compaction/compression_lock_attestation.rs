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
    if !holder.is_empty() && bound.wall.is_finite() && bound.monotonic.is_finite() {
        holders().lock().unwrap().insert(holder.to_owned(), bound);
    }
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
}
