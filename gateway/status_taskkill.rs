//! Windows tree-stop outcome handling. PID-only retries are not authorized.
use super::status::{pid_from_record, start_time, start_times_agree};
use serde_json::Value;
pub const TARGET_EXIT_WAIT_MS: u64 = 5000;
pub const COMMAND_TIMEOUT_MS: u64 = 10000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Stopped,
    WaitOnOriginalHandle(u64),
    RequestVerifiedTermination,
    Failed,
    Stale,
}
pub struct TreeTarget {
    pid: u32,
    started: f64,
}
impl TreeTarget {
    pub fn from_record(record: &Value, opened_pid: u32, opened_start: f64) -> Option<Self> {
        let pid = pid_from_record(record)?;
        let started = start_time(record)?;
        (pid == opened_pid && start_times_agree(opened_start, started))
            .then_some(Self { pid, started })
    }
    pub fn matches(&self, pid: u32, started: f64) -> bool {
        self.pid == pid && start_times_agree(self.started, started)
    }
    /// Only call with results from the same pinned process handle opened before the operation.
    pub fn taskkill_tree(
        &self,
        pid: u32,
        started: f64,
        result: Result<i32, std::io::ErrorKind>,
        exited: Option<bool>,
    ) -> Decision {
        if !self.matches(pid, started) {
            return Decision::Stale;
        }
        if exited == Some(true) || matches!(result, Ok(0)) {
            return Decision::Stopped;
        }
        match result {
            Ok(_) if exited.is_none() => Decision::WaitOnOriginalHandle(TARGET_EXIT_WAIT_MS),
            Err(std::io::ErrorKind::NotFound) => Decision::RequestVerifiedTermination,
            _ => Decision::Failed,
        }
    }
}

#[test]
fn exit_decision_requires_original_target() {
    use Decision::*;
    let target =
        TreeTarget::from_record(&serde_json::json!({"pid":7,"start_time":10}), 7, 10.).unwrap();
    assert_eq!(target.taskkill_tree(7, 11., Ok(0), Some(true)), Stale);
    assert_eq!(
        target.taskkill_tree(7, 10., Ok(1), None),
        WaitOnOriginalHandle(5000)
    );
    assert_eq!(target.taskkill_tree(7, 10., Ok(1), Some(false)), Failed);
    assert_eq!(target.taskkill_tree(7, 10., Ok(1), Some(true)), Stopped);
    assert_eq!(
        target.taskkill_tree(7, 10., Err(std::io::ErrorKind::NotFound), None),
        RequestVerifiedTermination
    );
}
