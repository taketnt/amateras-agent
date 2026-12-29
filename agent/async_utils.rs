//! Schedule through an explicitly supplied executor. Rejection drops the unpolled future.
use std::{
    future::Future,
    panic::{catch_unwind, AssertUnwindSafe},
};

pub fn safe_schedule_threadsafe<F, H, E>(
    future: F,
    schedule: Option<impl FnOnce(F) -> Result<H, E>>,
) -> Option<H>
where
    F: Future + Send + 'static,
{
    let schedule = schedule?;
    catch_unwind(AssertUnwindSafe(|| schedule(future)))
        .ok()?
        .ok()
}
pub fn consume_detached_task_result<T, E>(result: Result<T, E>) {
    drop(result)
}
#[test]
fn closed_executor_releases_future() {
    use std::sync::Arc;
    let owner = Arc::new(());
    let copy = owner.clone();
    let task = async move { drop(copy) };
    let result: Option<()> = safe_schedule_threadsafe(task, Some(|_| Err("closed")));
    assert!(result.is_none());
    assert_eq!(Arc::strong_count(&owner), 1);
}
