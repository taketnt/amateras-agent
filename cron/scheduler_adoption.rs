use super::executions::{Execution, Ledger, HANDOFF_ADOPTION_GRACE_SECONDS};
use rusqlite::{ErrorCode, Result};
use std::time::{Duration, Instant};
fn retry<T>(
    mut attempt: impl FnMut() -> Result<T>,
    mut pause: impl FnMut(f64) -> bool,
) -> Result<T> {
    let mut step: f64 = 0.25;
    loop {
        match attempt() {
            Err(e)
                if matches!(
                    e.sqlite_error_code(),
                    Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                ) =>
            {
                if !pause(step) {
                    return Err(e);
                }
                step = (step * 2.).min(2.);
            }
            other => return other,
        }
    }
}
pub fn adopt_with_retry(ledger: &mut Ledger, id: &str) -> Result<Option<Execution>> {
    let end = Instant::now() + Duration::from_secs_f64(HANDOFF_ADOPTION_GRACE_SECONDS);
    retry(
        || ledger.adopt_claimed_execution(id),
        |step| {
            use std::hash::{BuildHasher, RandomState};
            let jitter = RandomState::new().hash_one(id) as f64 / u64::MAX as f64;
            let delay = Duration::from_secs_f64(step * (1. + jitter) / 2.);
            if Instant::now() + delay >= end {
                return false;
            }
            std::thread::sleep(delay);
            true
        },
    )
}
pub fn raise_if_never_adopted(
    record: Option<&Execution>,
    returncode: i32,
    stderr_tail: &str,
) -> std::result::Result<(), String> {
    if record.is_some_and(|e| e.status == "claimed" && e.handoff_pending) {
        return Err(format!("cron external worker exited before ownership acknowledgement (exit {returncode}){stderr_tail}"));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_retry_contention() {
        let mut steps = Vec::new();
        let mut n = 0;
        retry(
            || {
                n += 1;
                if n <= 5 {
                    Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(261),
                        None,
                    ))
                } else {
                    Ok(())
                }
            },
            |s| {
                steps.push(s);
                true
            },
        )
        .unwrap();
        assert_eq!(steps, [0.25, 0.5, 1., 2., 2.]);
        assert!(retry::<()>(|| Err(rusqlite::Error::InvalidQuery), |_| panic!()).is_err());
    }
}
