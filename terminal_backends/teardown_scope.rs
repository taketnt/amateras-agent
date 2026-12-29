//! Track terminal finalizers, including panics and failures to spawn.
use super::terminal_scope::TerminalScope;
use std::{
    cell::Cell,
    io,
    path::Path,
    sync::{Condvar, Mutex},
    thread,
    time::Duration,
};
thread_local! {static DEPTH:Cell<usize>=const {Cell::new(0)};}
static PENDING: Mutex<usize> = Mutex::new(0);
static FINISHED: Condvar = Condvar::new();
struct Finalizer;
impl Drop for Finalizer {
    fn drop(&mut self) {
        let mut n = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        *n -= 1;
        FINISHED.notify_all();
    }
}
struct Depth;
impl Drop for Depth {
    fn drop(&mut self) {
        DEPTH.with(|v| v.set(v.get() - 1));
    }
}
pub fn teardown_in_progress<T>(run: impl FnOnce() -> T) -> T {
    DEPTH.with(|v| v.set(v.get() + 1));
    let _depth = Depth;
    run()
}
pub fn finalizer_must_hand_off(
    current: &TerminalScope,
    owner_home: Option<&Path>,
    on_event_loop: bool,
) -> bool {
    on_event_loop || DEPTH.with(|v| v.get() > 0) || owner_home.is_some_and(|h| h != current.home())
}
pub fn profile_home_scope<T>(
    current: &TerminalScope,
    home: &Path,
    load: impl FnOnce(&Path) -> Option<TerminalScope>,
    run: impl FnOnce(Option<&TerminalScope>) -> T,
) -> T {
    if current.home() == home || current.owner().is_some() {
        return run(Some(current));
    }
    let bound = load(home).filter(|s| s.owner().is_none() && s.home() == home);
    run(bound.as_ref())
}
pub fn start_finalizer_worker(
    name: &str,
    owner: TerminalScope,
    run: impl FnOnce(&TerminalScope) + Send + 'static,
) -> io::Result<thread::JoinHandle<()>> {
    if name.contains('\0') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    let pending = Finalizer;
    thread::Builder::new().name(name.into()).spawn(move || {
        let _pending = pending;
        teardown_in_progress(|| run(&owner))
    })
}
pub fn wait_for_finalizers(timeout: Duration) -> bool {
    let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let (remaining, _) = FINISHED
        .wait_timeout_while(pending, timeout, |n| *n != 0)
        .unwrap_or_else(|e| e.into_inner());
    *remaining == 0
}
