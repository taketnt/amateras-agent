//! Process-wide admission fence for cooperative backend retirement.
use serde_json::{json, Value};
use std::{
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};

pub static RETIREMENT: LazyLock<RetirementFence> = LazyLock::new(RetirementFence::default);

#[derive(Default)]
struct State {
    active: usize,
    preparing: bool,
    permit: Option<(String, Instant)>,
    committed: bool,
}

impl State {
    fn expire(&mut self, now: Instant) {
        if !self.committed && self.permit.as_ref().is_some_and(|(_, end)| now >= *end) {
            self.permit = None;
        }
    }

    fn matches(&self, token: &str) -> bool {
        !token.is_empty()
            && self
                .permit
                .as_ref()
                .is_some_and(|(current, _)| current == token)
    }
}

#[derive(Default)]
pub struct RetirementFence(Mutex<State>);

#[must_use = "hold the admission guard until the work has finished"]
pub struct Admission<'a>(&'a RetirementFence);

impl Drop for Admission<'_> {
    fn drop(&mut self) {
        self.0.lock().active -= 1;
    }
}

struct Preparing<'a>(&'a RetirementFence);

impl Drop for Preparing<'_> {
    fn drop(&mut self) {
        self.0.lock().preparing = false;
    }
}

fn urlsafe(bytes: [u8; 32]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut token = String::with_capacity(43);
    let (mut bits, mut n) = (0u16, 0);
    for byte in bytes {
        bits = (bits << 8) | u16::from(byte);
        n += 8;
        while n >= 6 {
            n -= 6;
            token.push(ABC[((bits >> n) & 63) as usize] as char);
        }
    }
    if n > 0 {
        token.push(ABC[((bits << (6 - n)) & 63) as usize] as char);
    }
    token
}

impl RetirementFence {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn active_count(&self) -> usize {
        self.lock().active
    }

    pub fn acquire(&self) -> Option<Admission<'_>> {
        let mut state = self.lock();
        state.expire(Instant::now());
        if state.preparing || state.permit.is_some() {
            return None;
        }
        state.active += 1;
        Some(Admission(self))
    }

    pub fn work<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        let _guard = self.acquire()?;
        Some(f())
    }

    /// Probe outside the lock to avoid a lock inversion with session and scheduler ledgers.
    /// The caller supplies fresh bytes from an OS cryptographic RNG, or None on failure.
    pub fn prepare(
        &self,
        idle_proof: impl FnOnce() -> Option<bool>,
        random: impl FnOnce() -> Option<[u8; 32]>,
    ) -> Value {
        {
            let mut state = self.lock();
            state.expire(Instant::now());
            if state.committed {
                let token = state.permit.as_ref().map(|(value, _)| value.as_str());
                return json!({"ok":true, "idle":true, "token":token});
            }
            if state.preparing || state.permit.is_some() || state.active != 0 {
                return json!({"ok":false, "idle":false});
            }
            state.preparing = true;
        }
        let _freeze = Preparing(self);
        let verdict = idle_proof();
        if verdict != Some(true) {
            return json!({"ok":false, "idle":verdict});
        }
        let Some(bytes) = random() else {
            return json!({"ok":false, "idle":null});
        };
        let token = urlsafe(bytes);
        let end = Instant::now() + Duration::from_secs(30);
        self.lock().permit = Some((token.clone(), end));
        json!({"ok":true, "idle":true, "token":token})
    }

    pub fn commit(&self, token: &str) -> Value {
        let mut state = self.lock();
        state.expire(Instant::now());
        let ok = state.matches(token);
        if ok {
            state.committed = true;
        }
        json!({"ok":ok})
    }

    pub fn cancel(&self, token: &str) -> Value {
        let mut state = self.lock();
        state.expire(Instant::now());
        let ok = !state.committed && state.matches(token);
        if ok {
            state.permit = None;
        }
        json!({"ok":ok})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_admission_can_cross_the_probe_and_commit_is_replayable() {
        let fence = RetirementFence::default();
        let admission = fence.acquire().unwrap();
        assert_eq!(fence.active_count(), 1);
        assert_eq!(fence.prepare(|| panic!(), || panic!())["ok"], false);
        drop(admission);
        let reply = fence.prepare(
            || {
                assert!(fence.acquire().is_none());
                assert_eq!(fence.prepare(|| panic!(), || panic!())["ok"], false);
                Some(true)
            },
            || Some([255; 32]),
        );
        let token = reply["token"].as_str().unwrap();
        assert_eq!(token, format!("{}8", "_".repeat(42)));
        assert_eq!(fence.commit("wrong")["ok"], false);
        assert_eq!(fence.commit(token)["ok"], true);
        fence.lock().permit.as_mut().unwrap().1 = Instant::now();
        assert_eq!(fence.prepare(|| panic!(), || panic!()), reply);
        assert_eq!(fence.cancel(token)["ok"], false);
        assert!(fence.acquire().is_none());
    }

    #[test]
    fn failed_probes_cancellation_and_expiration_reopen_admission() {
        let fence = RetirementFence::default();
        assert!(fence.prepare(|| None, || panic!())["idle"].is_null());
        assert_eq!(fence.prepare(|| Some(true), || None)["ok"], false);
        let permit = fence.prepare(|| Some(true), || Some([1; 32]));
        assert_eq!(fence.cancel(permit["token"].as_str().unwrap())["ok"], true);
        let permit = fence.prepare(|| Some(true), || Some([2; 32]));
        fence.lock().permit.as_mut().unwrap().1 = Instant::now();
        assert_eq!(fence.commit(permit["token"].as_str().unwrap())["ok"], false);
        assert_eq!(fence.work(|| 9), Some(9));
        assert_eq!(fence.active_count(), 0);
    }
}
