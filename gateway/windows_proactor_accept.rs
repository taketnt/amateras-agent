//! Model overlapped accept completion without taking ownership of a listener.
use std::io::{Error, ErrorKind};
pub fn dropped_peer(e: &Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
    ) || matches!(e.raw_os_error(), Some(64 | 10054 | 10014))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Accept,
    Rearm(u64),
    Propagate,
    CancelPending(u64),
    Cancelled,
    CloseLateConnection,
    Ignore,
}
#[derive(Default)]
pub struct GuardedAccept {
    pending: u64,
    done: bool,
}
impl GuardedAccept {
    pub fn pending(&self) -> Option<u64> {
        (!self.done).then_some(self.pending)
    }
    pub fn cancel(&mut self) -> Action {
        if self.done {
            return Action::Ignore;
        }
        self.done = true;
        Action::CancelPending(self.pending)
    }
    pub fn cancelled(&mut self, attempt: u64) -> Action {
        if self.pending() != Some(attempt) {
            return Action::Ignore;
        }
        self.done = true;
        Action::Cancelled
    }
    /// A synchronous 10014 is a genuine argument error. A completion with that
    /// code is recoverable. Rearming is queued by the host, never recursive.
    pub fn settle(&mut self, attempt: u64, error: Option<&Error>, synchronous: bool) -> Action {
        if self.pending() != Some(attempt) {
            return if error.is_none() {
                Action::CloseLateConnection
            } else {
                Action::Ignore
            };
        }
        if let Some(e) = error {
            if dropped_peer(e) && !(synchronous && e.raw_os_error() == Some(10014)) {
                if let Some(n) = self.pending.checked_add(1) {
                    self.pending = n;
                    return Action::Rearm(n);
                }
            }
            self.done = true;
            return Action::Propagate;
        }
        self.done = true;
        Action::Accept
    }
}
pub fn install_proactor_accept_guard(
    proactor: bool,
    accept_available: bool,
    installed: bool,
) -> Option<GuardedAccept> {
    (proactor && accept_available && !installed).then(GuardedAccept::default)
}
