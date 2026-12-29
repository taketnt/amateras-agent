//! Per-worker cleanup. Callbacks must be registered on their owning worker.
use std::{
    cell::RefCell,
    panic::{catch_unwind, AssertUnwindSafe},
};
type Cleanup = Box<dyn FnOnce() -> bool>;
thread_local! {
    static CLEANUP: RefCell<Vec<Cleanup>> = const { RefCell::new(Vec::new()) };
}
pub fn on_turn_exit(cleanup: impl FnOnce() -> bool + 'static) {
    CLEANUP.with(|stack| stack.borrow_mut().push(Box::new(cleanup)));
}
/// Drain in reverse registration order. A failed reset retires the worker,
/// including any state installed from within a cleanup callback.
pub fn reset_reused_thread_state() -> bool {
    let mut hooks = CLEANUP.with(|stack| std::mem::take(&mut *stack.borrow_mut()));
    let mut reusable = true;
    while let Some(hook) = hooks.pop() {
        if !catch_unwind(AssertUnwindSafe(hook)).unwrap_or(false) {
            reusable = false
        }
    }
    reusable && CLEANUP.with(|s| s.borrow().is_empty())
}
