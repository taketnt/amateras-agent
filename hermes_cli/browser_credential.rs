//! Local grant generation tracking. The web host owns the credential and
//! supplies only a generation to this registry. A grant never returns a secret.
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy)]
pub struct Generation([u8; 32]);

/// Called locally when the owning host issues a browser credential. No
/// credential is retained, logged, forwarded, or read from a browser profile.
pub fn generation_of(local: &[u8]) -> Option<Generation> {
    (!local.is_empty()).then(|| Generation(Sha256::digest(local).into()))
}

impl Generation {
    pub fn hex(&self) -> String {
        use std::fmt::Write;
        let mut text = String::with_capacity(64);
        for b in self.0 {
            let _ = write!(text, "{b:02x}");
        }
        text
    }

    fn same(&self, other: &Self) -> bool {
        let mut diff = 0u8;
        for (left, right) in self.0.iter().zip(other.0) {
            diff |= std::hint::black_box(*left ^ right);
        }
        diff == 0
    }
}

type Revoker = Arc<dyn Fn(Generation) -> usize + Send + Sync>;

#[derive(Default)]
struct State {
    generation: Option<Generation>,
    revokers: BTreeMap<String, Revoker>,
}

#[derive(Default)]
pub struct BrowserCredential(Mutex<State>);

impl BrowserCredential {
    pub fn generation(&self) -> Option<Generation> {
        self.0.lock().ok()?.generation
    }

    pub fn is_current(&self, recorded: Option<Generation>) -> bool {
        self.current_if(recorded).is_some()
    }

    pub fn current_if(&self, recorded: Option<Generation>) -> Option<Generation> {
        let expected = recorded?;
        self.generation().filter(|current| current.same(&expected))
    }

    pub fn on_rotate(
        &self,
        name: &str,
        revoke: impl Fn(Generation) -> usize + Send + Sync + 'static,
    ) -> Result<(), &'static str> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| "credential registry unavailable")?;
        let previous = state.revokers.insert(name.into(), Arc::new(revoke));
        drop(state);
        drop(previous);
        Ok(())
    }

    /// The owner supplies a fresh generation after invalidating its old login.
    /// Revokers receive only the old generation, so concurrent renewal cannot
    /// close a newly issued viewer grant. Callbacks run outside the mutex.
    pub fn rotate(&self, next: Generation) -> Result<BTreeMap<String, usize>, &'static str> {
        let (old, callbacks) = {
            let mut state = self
                .0
                .lock()
                .map_err(|_| "credential registry unavailable")?;
            if state.generation.is_some_and(|g| g.same(&next)) {
                return Err("generation unchanged");
            }
            (state.generation.replace(next), state.revokers.clone())
        };
        let Some(previous) = old else {
            return Ok(BTreeMap::new());
        };
        let mut counts = BTreeMap::new();
        let mut failed = false;
        for (name, callback) in callbacks {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(previous))) {
                Ok(count) => {
                    counts.insert(name, count);
                }
                Err(_) => failed = true,
            }
        }
        if failed {
            return Err("generation replaced but revocation failed");
        }
        Ok(counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_and_missing_grants_fail_and_registration_replaces_by_name() {
        let registry = BrowserCredential::default();
        let a = generation_of(b"local-a").unwrap();
        let b = generation_of(b"local-b").unwrap();
        assert!(!registry.is_current(None));
        assert!(generation_of(b"").is_none());
        registry.rotate(a).unwrap();
        assert!(registry.is_current(Some(a)));
        registry.on_rotate("viewer", |_| 1).unwrap();
        registry
            .on_rotate("viewer", move |old| if old.same(&a) { 3 } else { 0 })
            .unwrap();
        assert_eq!(registry.rotate(b).unwrap()["viewer"], 3);
        assert!(!registry.is_current(Some(a)));
        assert!(registry.is_current(Some(b)));
        assert!(registry.rotate(b).is_err());
        assert_eq!(b.hex().len(), 64);
    }
}
