//! Ownership handoff for a host-provided process handle. No process launcher.
use std::sync::Mutex;
enum State<T> {
    Pending,
    Ready(T),
    Cancelled,
    Taken,
}
pub struct Acquisition<T> {
    state: Mutex<State<T>>,
}
impl<T> Default for Acquisition<T> {
    fn default() -> Self {
        Self {
            state: Mutex::new(State::Pending),
        }
    }
}
/// Handles must release their resources on Drop. Always drop outside the lock.
impl<T> Acquisition<T> {
    pub fn created(&self, process: T) -> Result<(), T> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(*state, State::Pending) {
            return Err(process);
        }
        *state = State::Ready(process);
        Ok(())
    }
    pub fn cancel(&self) -> bool {
        let old = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*state, State::Taken | State::Cancelled) {
                return false;
            }
            std::mem::replace(&mut *state, State::Cancelled)
        };
        drop(old);
        true
    }
    pub fn acquire_process(&self) -> Result<Option<T>, &'static str> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match &*state {
            State::Pending => Ok(None),
            State::Cancelled => Err("cancelled"),
            State::Taken => Err("already_acquired"),
            State::Ready(_) => match std::mem::replace(&mut *state, State::Taken) {
                State::Ready(p) => Ok(Some(p)),
                _ => unreachable!(),
            },
        }
    }
}

crate::native::inputs::required! {
    State {
        cancelled,
        process,
    }
}

crate::native::inputs::assign! {
    State {
        set_cancelled ["cancelled"] => true,
        set_process ["process"],
    }
}
