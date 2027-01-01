//! Process checkpoint codec. All storage calls use an explicitly authorized profile host.
use super::{
    process_registry::{
        Checkpoint, Exit, ProcessHost, ProcessKey, RegistryResult, MAX_OUTPUT_CHARS, MAX_PROCESSES,
    },
    process_registry_output_log::adoptable_log,
    process_registry_ownership::Fate,
};
use crate::tools::{
    process_registry_access::{session_action_allowed, Caller},
    process_registry_stdin::InputKind,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("proc_")
        .is_some_and(|s| (4..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
/// Storage is restricted to authenticated, profile-local, no-follow paths. Compare-and-swap
/// must hold the profile lock through private (0600) atomic replacement or deletion.
pub trait RecordHost: ProcessHost {
    fn profile_home(&self) -> &Path;
    fn owner_pid(&self) -> u32;
    fn read_record(&self, path: &Path) -> RegistryResult<Option<Vec<u8>>>;
    fn compare_replace(
        &mut self,
        path: &Path,
        expected: Option<&[u8]>,
        next: Option<&[u8]>,
    ) -> RegistryResult<bool>;
    fn process_fate(&self, key: &ProcessKey) -> RegistryResult<Fate>;
    fn verified_log(&self, _key: &ProcessKey, _log: &Path) -> bool {
        false
    }
    fn parent_session(&self, row: &Checkpoint) -> Option<String>;
    fn output_log(&self, _key: &ProcessKey) -> Option<PathBuf> {
        None
    }
}
pub fn checkpoint_path(home: &Path) -> PathBuf {
    home.join("processes.json")
}
pub(super) fn encode(host: &impl RecordHost, row: &Checkpoint) -> RegistryResult<Value> {
    if !valid_id(&row.key.id)
        || (row.running() && row.key.pid.is_none_or(|p| p == 0))
        || row.key.generation == 0
        || !row.owner.identified()
        || !row.owner.sandbox_key.is_empty()
    {
        return Err("invalid local process identity");
    }
    let mut record = json!({"session_id":row.key.id,"command":host.redact(&row.command),
        "owner_task_id":row.owner.task_id,"task_id":row.task_id,"session_key":row.owner.session_key,
        "pid":row.key.pid,"pid_scope":"host","host_start_time":row.key.generation,
        "started_at":row.started_at,"notify_on_complete":row.notify_on_complete,
        "consumed":row.consumed,"total_output_chars":row.total_output_chars,
        "parent_session_id":host.parent_session(row),"owner_pid":host.owner_pid(),
        "handoff_note":row.handoff_note.as_deref().map(|v|host.redact(v))});
    if let Some(log) = host.output_log(&row.key).filter(|_| row.running()) {
        if !adoptable_log(host.profile_home(), &log, &row.key) || !host.verified_log(&row.key, &log)
        {
            return Err("unverified process log");
        }
        record["output_log"] = json!(log.to_str().ok_or("non-UTF8 log path")?);
    }
    if let Some(exit) = &row.exit {
        record["id"] = json!(row.key.id);
        record["exit_code"] = json!(exit.code);
        record["completion_reason"] = json!(host.redact(&exit.reason));
        record["termination_source"] = json!(exit.source.as_deref().map(|s| host.redact(s)));
        record["output"] = json!(super::process_registry_results::output_tail(
            host,
            row,
            MAX_OUTPUT_CHARS
        ));
    }
    Ok(record)
}
pub(super) fn decode(
    host: &impl RecordHost,
    r: &Value,
    finished: bool,
) -> RegistryResult<Checkpoint> {
    let text = |k: &str| r[k].as_str().unwrap_or_default().to_string();
    let id = r["session_id"]
        .as_str()
        .or_else(|| r["id"].as_str())
        .filter(|s| valid_id(s))
        .ok_or("invalid process id")?;
    if r["pid_scope"].as_str().is_some_and(|s| s != "host") || !text("sandbox_key").is_empty() {
        return Err("foreign process scope");
    }
    let generation = r["host_start_time"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or("missing process generation")?;
    let pid = r["pid"]
        .as_u64()
        .and_then(|p| u32::try_from(p).ok())
        .filter(|p| *p > 0);
    if !finished && pid.is_none() {
        return Err("missing host pid");
    }
    let owner = Caller {
        task_id: text("owner_task_id"),
        session_key: text("session_key"),
        sandbox_key: String::new(),
    };
    if !owner.identified() {
        return Err("missing process owner");
    }
    let exit = if finished {
        let code = if r["exit_code"].is_null() {
            None
        } else {
            Some(
                r["exit_code"]
                    .as_i64()
                    .and_then(|v| i32::try_from(v).ok())
                    .ok_or("invalid exit code")?,
            )
        };
        Some(Exit {
            code,
            reason: host.redact(&text("completion_reason")),
            source: r["termination_source"].as_str().map(|s| host.redact(s)),
        })
    } else {
        None
    };
    Ok(Checkpoint {
        key: ProcessKey {
            id: id.into(),
            pid,
            generation,
        },
        owner,
        task_id: text("task_id"),
        command: host.redact(&text("command")),
        started_at: r["started_at"]
            .as_u64()
            .or_else(|| {
                r["started_at"]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map(|v| v as u64)
            })
            .ok_or("invalid start time")?,
        total_output_chars: r["total_output_chars"].as_u64().unwrap_or_default(),
        output: if finished {
            host.redact(&text("output"))
        } else {
            String::new()
        },
        exit,
        notify_on_complete: r["notify_on_complete"] == true,
        consumed: r["consumed"] == true,
        handoff_note: r["handoff_note"].as_str().map(|s| host.redact(s)),
        input: InputKind::Detached,
    })
}
fn entries(bytes: Option<&[u8]>) -> RegistryResult<Vec<Value>> {
    let Some(bytes) = bytes else {
        return Ok(vec![]);
    };
    let rows: Vec<Value> =
        serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes))
            .map_err(|_| "invalid checkpoint JSON")?;
    let mut seen = BTreeSet::new();
    for r in &rows {
        let id = r["session_id"]
            .as_str()
            .filter(|s| valid_id(s))
            .ok_or("invalid process id")?;
        if !seen.insert(id) {
            return Err("duplicate process id");
        }
    }
    Ok(rows)
}
/// Replace only this host's records. Preserve entries of unrelated workers, including live handoffs.
pub fn write_checkpoint(host: &mut impl RecordHost, rows: &[Checkpoint]) -> RegistryResult<()> {
    let path = checkpoint_path(host.profile_home());
    let old = host.read_record(&path)?;
    let mut records = entries(old.as_deref())?;
    let mut seen = BTreeSet::new();
    for row in rows {
        if !row.owner.sandbox_key.is_empty() {
            continue;
        }
        if !seen.insert(&row.key.id) {
            return Err("duplicate process id");
        }
        let encoded = encode(host, row)?;
        if let Some(index) = records.iter().position(|r| r["session_id"] == row.key.id) {
            let prev = decode(host, &records[index], false)?;
            if prev.key != row.key || prev.owner != row.owner || prev.started_at != row.started_at {
                return Err("checkpoint owner or generation changed");
            }
            records.remove(index);
        }
        if row.running() {
            if host.process_fate(&row.key)? != Fate::Running {
                return Err("process generation changed");
            }
            records.push(encoded);
        }
    }
    let bytes = serde_json::to_vec(&records).map_err(|_| "checkpoint encoding failed")?;
    if host.compare_replace(&path, old.as_deref(), Some(&bytes))? {
        Ok(())
    } else {
        Err("checkpoint changed concurrently")
    }
}
pub fn recover_from_checkpoint(
    host: &impl RecordHost,
    caller: &Caller,
) -> RegistryResult<Vec<Checkpoint>> {
    if !caller.identified() || !caller.sandbox_key.is_empty() {
        return Ok(vec![]);
    }
    let raw = host.read_record(&checkpoint_path(host.profile_home()))?;
    let mut out = vec![];
    for r in entries(raw.as_deref())? {
        let Ok(row) = decode(host, &r, false) else {
            continue;
        };
        if !session_action_allowed(host, &row, caller) {
            continue;
        }
        if host.process_fate(&row.key)? != Fate::Running {
            continue;
        }
        if let Some(path) = r["output_log"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(Path::new)
        {
            if !adoptable_log(host.profile_home(), path, &row.key)
                || !host.verified_log(&row.key, path)
            {
                continue;
            }
        }
        if out.len() >= MAX_PROCESSES {
            return Err("checkpoint capacity exceeded");
        }
        out.push(row)
    }
    Ok(out)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        command => "unknown",
        host_start_time,
        output_log,
        owner_task_id => "",
        pid,
        pid_scope => "host",
        session_id,
        systemd_unit => "",
        task_id => "",
    }
    Item {
        session_id,
    }
}

crate::native::inputs::required! {
    Entry {
        session_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        sandbox_key => "",
    }
}

crate::native::inputs::assign! {
    Entry {
        set_command ["command"],
        set_owner_pid ["owner_pid"],
        set_owner_task_id ["owner_task_id"],
    }
    Fields {
        set_output_log ["output_log"],
    }
}
