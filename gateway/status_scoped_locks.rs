//! A PID is meaningful only in its own namespace. Unknown liveness never authorizes removal.
use super::{
    runtime_ownership::canonical_home,
    status::{pid_from_record, start_time, start_times_agree},
    status_pid_records::ProcessState,
};
use serde_json::Value;
use std::path::Path;
pub enum Namespace<'a> {
    Single,
    Local(&'a str),
    Unknown,
}
pub fn scoped_lock_pid_is_ours(record: &Value, namespace: &Namespace<'_>) -> bool {
    if record["pidns"].is_null() {
        return true;
    }
    match namespace {
        Namespace::Single => true,
        Namespace::Local(id) => !id.is_empty() && record["pidns"].as_str() == Some(*id),
        Namespace::Unknown => false,
    }
}
pub fn scoped_lock_record_is_own_home(record: &Value, home: &Path) -> bool {
    let Some(path) = record["amateras_home"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(Path::new)
    else {
        return false;
    };
    path.is_absolute()
        && canonical_home(path).is_ok_and(|p| canonical_home(home).is_ok_and(|h| p == h))
}
pub fn scoped_lock_conflict(record: &Value, resource: &str, home: &Path) -> (String, bool) {
    let pid = pid_from_record(record)
        .map(|n| format!(" (PID {n})"))
        .unwrap_or_default();
    if scoped_lock_record_is_own_home(record, home) {
        return (
            format!("{resource} is still held by this profile{pid}. Retry after shutdown."),
            true,
        );
    }
    (
        format!("{resource} is already in use by another owner{pid}."),
        false,
    )
}
fn same_owner(a: &Value, b: &Value) -> bool {
    if pid_from_record(b).is_none() {
        return true;
    }
    pid_from_record(a) == pid_from_record(b)
        && a["pidns"] == b["pidns"]
        && match (start_time(a), start_time(b)) {
            (Some(x), Some(y)) => start_times_agree(x, y),
            _ => true,
        }
}
pub enum ForeignLock {
    Released,
    Held(Value),
    Unknown,
}
pub fn scoped_lock_record_is_stale(
    record: &Value,
    namespace: &Namespace<'_>,
    foreign: impl FnOnce(&Path) -> ForeignLock,
    probe: impl FnOnce(u32) -> ProcessState,
    gateway: impl FnOnce(u32) -> Option<bool>,
    stopped: impl FnOnce(u32) -> bool,
) -> bool {
    let Some(pid) = pid_from_record(record) else {
        return false;
    };
    let process = record["metadata"]["owner_kind"] == "process";
    if !scoped_lock_pid_is_ours(record, namespace) {
        let Some(home) = record["amateras_home"]
            .as_str()
            .map(Path::new)
            .filter(|p| p.is_absolute())
        else {
            return false;
        };
        if process {
            return false;
        }
        return match foreign(home) {
            ForeignLock::Released => true,
            ForeignLock::Held(holder) => !same_owner(record, &holder),
            ForeignLock::Unknown => false,
        };
    }
    match probe(pid) {
        ProcessState::Absent => true,
        ProcessState::Unknown => false,
        ProcessState::Running(now) if now.is_finite() && now > 0.0 => {
            start_time(record).is_some_and(|saved| !start_times_agree(now, saved))
                || (!process && gateway(pid) == Some(false))
                || stopped(pid)
        }
        _ => false,
    }
}
/// Only the storage host may compare and remove a lock atomically.
pub fn release_scoped_lock(
    record: &Value,
    home: &Path,
    namespace: &Namespace<'_>,
    owner_pid: u32,
    owner_start: f64,
    remove_if_unchanged: impl FnOnce(&Value) -> bool,
) -> bool {
    pid_from_record(record) == Some(owner_pid)
        && scoped_lock_pid_is_ours(record, namespace)
        && scoped_lock_record_is_own_home(record, home)
        && start_time(record).is_some_and(|t| start_times_agree(t, owner_start))
        && remove_if_unchanged(record)
}

crate::native::inputs::fields! {
    Metadata {
        owner_kind,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        pid,
        pidns,
        start_time,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        metadata,
        pid,
        pidns,
        scope,
        start_time,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Holder {
        pid,
        pidns,
        start_time,
    }
}

crate::native::inputs::checks! {
    Metadata {
        owner_kind_is_process ["owner_kind"] eq => "process",
    }
}
