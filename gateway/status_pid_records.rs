use super::status::{pid_from_record, read_json_file, start_time, start_times_agree};
use serde_json::Value;
use std::{path::Path, sync::Mutex};

pub enum ProcessState {
    Absent,
    Unknown,
    Running(f64),
}
pub fn names_a_previous_gateway(
    pid_record: &Value,
    lock_record: &Value,
    probe: impl FnOnce(u32) -> ProcessState,
) -> bool {
    let (Some(pid), Some(recorded), Some(held)) = (
        pid_from_record(pid_record),
        start_time(pid_record),
        start_time(lock_record),
    ) else {
        return false;
    };
    if start_times_agree(held, recorded) {
        return false;
    }
    match probe(pid) {
        ProcessState::Absent => true,
        ProcessState::Running(t) => t.is_finite() && t > 0.0 && !start_times_agree(t, recorded),
        ProcessState::Unknown => false,
    }
}
pub fn strict_identity_records(
    path: &Path,
    lock: Option<Value>,
    probe: impl FnOnce(u32) -> ProcessState,
) -> Vec<Option<Value>> {
    if matches!(path.try_exists(), Ok(false)) {
        return vec![lock];
    }
    let pid = read_json_file(path, true);
    if let (Some(p), Some(l)) = (&pid, &lock) {
        if names_a_previous_gateway(p, l, probe) {
            return vec![lock];
        }
    }
    vec![pid, lock]
}
pub fn own_start_time(read: impl FnOnce(u32) -> Option<u64>) -> Option<u64> {
    static CACHE: Mutex<Option<(u32, u64)>> = Mutex::new(None);
    let pid = std::process::id();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, t)) = *cache {
        if id == pid {
            return Some(t);
        }
    }
    let time = read(pid)?;
    *cache = Some((pid, time));
    Some(time)
}

#[test]
fn stale_pid_requires_evidence_of_a_different_instance() {
    use serde_json::json;
    let pid = json!({"pid":7,"start_time":10});
    let lock = json!({"pid":8,"start_time":20});
    assert!(!names_a_previous_gateway(
        &pid,
        &json!({"pid":8,"start_time":10}),
        |_| panic!()
    ));
    assert!(!names_a_previous_gateway(&pid, &lock, |_| {
        ProcessState::Unknown
    }));
    assert!(!names_a_previous_gateway(&pid, &lock, |_| {
        ProcessState::Running(10.0005)
    }));
    assert!(names_a_previous_gateway(&pid, &lock, |_| {
        ProcessState::Running(30.)
    }));
    assert!(names_a_previous_gateway(&pid, &lock, |_| {
        ProcessState::Absent
    }));
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    LockRecord {
        start_time,
    }
    PidRecord {
        start_time,
    }
}
