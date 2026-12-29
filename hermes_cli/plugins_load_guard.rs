//! One gate per plugin load. The owner and registration worker share the same gate.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

pub fn is_registrar(method: &str) -> bool {
    method.starts_with("register_") || matches!(method, "subscribe" | "on_unload")
}

#[derive(Default)]
pub struct LoadGuard {
    abandoned: AtomicBool,
    mutation: Mutex<()>,
}

impl LoadGuard {
    pub fn abandoned(&self) -> bool {
        self.abandoned.load(Ordering::Acquire)
    }

    /// Pass only the registry mutation here. Build plugin resources outside
    /// the critical section and never invoke plugin code under this lock.
    pub fn register<T>(&self, method: &str, commit: impl FnOnce() -> T) -> Option<T> {
        if !is_registrar(method) || self.abandoned() {
            return None;
        }
        let _gate = self.mutation.lock().ok()?;
        if self.abandoned() {
            return None;
        }
        Some(commit())
    }

    /// Prevent late registration and wait for any in-flight commit before
    /// sweeping. Cleanup runs once, outside the registry mutation lock.
    pub fn abandon_load(&self, sweep: impl FnOnce()) -> bool {
        if self.abandoned.swap(true, Ordering::AcqRel) {
            return false;
        }
        drop(self.mutation.lock().unwrap_or_else(|e| e.into_inner()));
        sweep();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_all_registrar_kinds_including_future_ones() {
        let guard = LoadGuard::default();
        assert!(!is_registrar("register"));
        assert!(!is_registrar("subscriptions"));
        assert_eq!(guard.register("register_platform", || 3), Some(3));
        assert!(guard.abandon_load(|| {
            assert!(guard.abandoned());
            assert!(guard.register("register_tool", || ()).is_none());
        }));
        assert!(!guard.abandon_load(|| panic!("duplicate cleanup")));
        for name in ["subscribe", "on_unload", "register_future"] {
            assert!(is_registrar(name));
            assert_eq!(guard.register(name, || true), None);
        }
    }

    #[test]
    fn timed_out_worker_cannot_register_after_cleanup() {
        let guard = LoadGuard::default();
        let (resume, paused) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let gate = &guard;
            let worker = scope.spawn(move || {
                paused.recv().unwrap();
                gate.register("register_hook", || "late")
            });
            assert!(guard.abandon_load(|| {}));
            resume.send(()).unwrap();
            assert_eq!(worker.join().unwrap(), None);
        });
    }
}
