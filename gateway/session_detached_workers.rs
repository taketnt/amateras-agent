//! Recovery snapshots and peer identity checks, without reconnecting or signalling workers.
use crate::persistence::{
    sqlite::workers::_runtime_workers, workers::executions::UNVERIFIED_CHECK_OFFSETS_S,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
pub const HANDSHAKE_SECONDS: u64 = 15;
pub const MAX_UNIX_PATH: usize = 100;
pub fn detach_enabled(config: &Value, peer_credentials_available: bool) -> bool {
    cfg!(target_os = "linux")
        && peer_credentials_available
        && config["gateway"]["detached_workers"] == true
}
/// All directories must have been created privately by the owner.
pub fn socket_path(outbox: &Path, private_roots: &[PathBuf], nonce: &str) -> Option<PathBuf> {
    let direct = outbox.join("control.sock");
    if direct.is_absolute() && direct.as_os_str().len() <= MAX_UNIX_PATH {
        return Some(direct);
    }
    if nonce.len() != 16 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    private_roots
        .iter()
        .filter(|p| p.is_absolute())
        .map(|p| p.join(format!("amw-{nonce}")).join("w.sock"))
        .find(|p| p.as_os_str().len() <= MAX_UNIX_PATH)
}
pub struct Peer {
    pub pid: u32,
    pub uid: u32,
    pub birth: f64,
    pub zombie: bool,
}
pub fn verify_handshake(
    record: &Value,
    peer: &Peer,
    owner_uid: u32,
    hello: &Value,
    elapsed: Duration,
) -> bool {
    if elapsed >= Duration::from_secs(HANDSHAKE_SECONDS)
        || peer.zombie
        || peer.pid == 0
        || peer.uid != owner_uid
        || record["birth"].as_f64() != Some(peer.birth)
        || record["pid"].as_u64() != Some(peer.pid as u64)
        || record["execution_id"].as_str().is_none_or(str::is_empty)
        || record["generation"].as_u64().unwrap_or(0) == 0
    {
        return false;
    }
    *hello
        == json!({"type":"hello","pid":record["pid"],"birth":record["birth"],
        "execution_id":record["execution_id"],"generation":record["generation"]})
}
pub struct ResumeSlot {
    pub record: Value,
    pub session_id: String,
    pub generation: i64,
    pub batch_ids: Vec<String>,
    pub stop_requested: bool,
    epoch: u64,
}
impl ResumeSlot {
    pub fn resume_scope(&self) -> Value {
        let r = &self.record;
        json!({"session_id":r["session_id"],"execution_id":r["execution_id"],"generation":self.generation,
            "pid":r["pid"],"birth":r["birth"],"epoch":self.epoch})
    }
}
pub fn read_resume_slots(
    db: &Connection,
    epoch: u64,
) -> Result<BTreeMap<String, ResumeSlot>, &'static str> {
    let tx = db
        .unchecked_transaction()
        .map_err(|_| "storage_unavailable")?;
    let records = _runtime_workers::read_detached_reservations(&tx, epoch)
        .map_err(|_| "worker_reservations_unavailable")?;
    let mut slots = BTreeMap::new();
    for record in records {
        let id = record["admission_id"].as_str().ok_or("invalid_worker")?;
        let generation = record["generation"]
            .as_i64()
            .filter(|g| *g > 0)
            .ok_or("invalid_generation")?;
        let sid: Option<String> = tx
            .query_row(
                "SELECT target_session_id FROM session_admissions WHERE admission_id=?1
            AND status='started' AND owner_epoch=?2 AND generation=?3",
                params![id, epoch, generation],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "storage_unavailable")?;
        let Some(sid) = sid else { continue };
        let mut siblings=tx.prepare("SELECT admission_id FROM session_admissions WHERE target_session_id=?1 AND status='started'
            AND owner_epoch=?2 AND generation=?3 AND admission_id<>?4 ORDER BY seq").map_err(|_|"storage_unavailable")?;
        let batch_ids = siblings
            .query_map(params![sid, epoch, generation, id], |r| {
                r.get::<_, String>(0)
            })
            .map_err(|_| "storage_unavailable")?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| "storage_unavailable")?;
        let stop_requested = record["stop_generation"] == generation;
        let slot = ResumeSlot {
            record,
            session_id: sid.clone(),
            generation,
            batch_ids,
            stop_requested,
            epoch,
        };
        if slots.insert(sid, slot).is_some() {
            return Err("conflicting_workers");
        }
    }
    tx.commit().map_err(|_| "storage_unavailable")?;
    Ok(slots)
}
pub fn read_hold_slots(
    db: &Connection,
    epoch: u64,
) -> Result<BTreeMap<String, Value>, &'static str> {
    let tx = db
        .unchecked_transaction()
        .map_err(|_| "storage_unavailable")?;
    let rows = _runtime_workers::read_detached_holds(&tx, epoch)
        .map_err(|_| "worker_holds_unavailable")?;
    let mut holds = BTreeMap::new();
    for hold in rows {
        let id = hold["execution_id"]
            .as_str()
            .ok_or("invalid_hold")?
            .to_string();
        if holds.insert(id, hold).is_some() {
            return Err("conflicting_holds");
        }
    }
    tx.commit().map_err(|_| "storage_unavailable")?;
    Ok(holds)
}
pub fn unverified_check_due_times(hold: &Value) -> Vec<f64> {
    let (Some(first), Some(end)) = (
        hold["first_detected_at"].as_f64(),
        hold["check_deadline_at"].as_f64(),
    ) else {
        return vec![];
    };
    UNVERIFIED_CHECK_OFFSETS_S
        .iter()
        .map(|offset| first + *offset)
        .filter(|t| *t <= end + 1e-6)
        .map(|t| t.min(end))
        .collect()
}
pub fn project_held_turns(
    holds: &BTreeMap<String, Value>,
    session: &str,
    rows: &mut [Value],
    now: f64,
) {
    for hold in holds.values().filter(|h| h["target_session_id"] == session) {
        let Some(head) = rows
            .iter()
            .find(|r| r["admission_id"] == hold["admission_id"])
        else {
            continue;
        };
        let Some(epoch) = head["owner_epoch"].as_i64() else {
            continue;
        };
        let (Some(first), Some(end)) = (
            hold["first_detected_at"].as_f64(),
            hold["check_deadline_at"].as_f64(),
        ) else {
            continue;
        };
        for row in rows.iter_mut() {
            if row["status"] == "unknown"
                && row["owner_epoch"] == epoch
                && row["generation"] == hold["generation"]
                && row.get("target_session_id").is_none_or(|s| s == session)
            {
                row["detached_hold"] = json!({"first_detected_at":first,"check_deadline_at":end,"remaining_seconds":(end-now.max(first)).max(0.0)})
            }
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        stop_generation,
    }
}

crate::native::inputs::required! {
    Head {
        owner_epoch,
    }
    Hold {
        admission_id,
        check_deadline_at,
        execution_id,
        first_detected_at,
        generation,
        pid,
        target_session_id,
    }
    Params {
        admission_id,
        execution_generation,
    }
    Record {
        admission_id,
        birth,
        execution_id,
        generation,
        pid,
        socket,
    }
    Row {
        admission_id,
        generation,
        owner_epoch,
        status,
        target_session_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Gateway {
        detached_workers,
    }
    Hold {
        stop_generation,
    }
}

crate::native::inputs::edits! {
    Row {
        pop_stop_generation remove ["stop_generation"] => null,
    }
}

crate::native::inputs::assign! {
    Row {
        set_detached_hold ["detached_hold"],
        set_stop_generation ["stop_generation"],
    }
}

crate::native::inputs::checks! {
    Gateway {
        detached_workers_is_true ["detached_workers"] eq => true,
    }
}

/// Pick only an expired hold for the durable leader of the requested group.
/// The owner must still compare the reservation again when committing its probe.
pub fn expired_hold<'a>(
    holds: &'a BTreeMap<String, Value>,
    sid: &str,
    leader: &str,
    generation: i64,
    now: f64,
) -> Option<&'a Value> {
    if sid.is_empty() || leader.is_empty() || generation < 1 || !now.is_finite() {
        return None;
    }
    let mut found = holds.iter().filter(|(_, h)| {
        h["target_session_id"] == sid
            && h["admission_id"] == leader
            && h["generation"] == generation
    });
    let (key, h) = found.next()?;
    if found.next().is_some() || key.trim().is_empty() || h["execution_id"] != key.as_str() {
        return None;
    }
    let deadline = h["check_deadline_at"].as_f64()?;
    (deadline.is_finite() && deadline >= 0.0 && now >= deadline).then_some(h)
}
