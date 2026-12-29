//! Bounded retry for replay-safe transcript reads during session resume.

use std::{thread, time::Duration};

/// Retries once, and only on store contention. Never wrap agent construction or a
/// non-idempotent operation: the closure may run twice.
pub fn read_with_retry<T, E>(
    mut read: impl FnMut() -> Result<T, E>,
    is_contention: impl FnOnce(&E) -> bool,
) -> Result<T, E> {
    match read() {
        Err(error) if is_contention(&error) => {
            thread::sleep(Duration::from_millis(250));
            read()
        }
        result => result,
    }
}
