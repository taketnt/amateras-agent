//! Retained local receipts. Filter by lineage before returning even a partial match.
use super::{
    process_registry::{Checkpoint, ProcessHost, RegistryResult},
    process_registry_checkpoint::{decode, encode, valid_id, RecordHost},
};
use crate::{
    session_rules::automation::{
        admits_identity, encode_completion_identity, process_completion_identity,
    },
    tools::process_registry_access::{session_action_allowed, Caller},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const RESULT_RETENTION_SECONDS: u64 = 7 * 24 * 60 * 60;
pub const MAX_RETAINED_RESULTS: usize = 64;
pub const COMPLETION_OUTPUT_CHARS: usize = 2000;
pub fn result_dir(home: &Path) -> PathBuf {
    home.join("logs").join("process-results")
}
pub trait ResultHost: RecordHost {
    /// File stems and modification times from this profile's private result directory.
    fn result_index(&self) -> RegistryResult<Vec<(String, u64)>>;
    fn session_id(&self, caller: &Caller) -> Option<String>;
    fn matching_admissions(
        &self,
        parent: &str,
        route: &str,
        identity: &str,
    ) -> RegistryResult<Vec<Value>>;
    /// Delete only if the indexed modification time and file identity still match.
    fn prune_if_unchanged(&mut self, id: &str, modified: u64) -> RegistryResult<bool>;
}
pub fn plain_output(text: &str) -> String {
    enum State {
        Text,
        Escape,
        Csi,
        String,
        End,
    }
    let mut state = State::Text;
    let mut out = String::new();
    for ch in text.chars() {
        state = match state {
            State::Text => match ch {
                '\x1b' => State::Escape,
                '\u{9b}' => State::Csi,
                '\u{9d}' => State::String,
                _ => {
                    if !ch.is_control() || matches!(ch, '\n' | '\r' | '\t') {
                        out.push(ch)
                    }
                    State::Text
                }
            },
            State::Escape => match ch {
                '[' => State::Csi,
                ']' | 'P' | '_' | '^' => State::String,
                _ => State::Text,
            },
            State::Csi => {
                if ('@'..='~').contains(&ch) {
                    State::Text
                } else {
                    State::Csi
                }
            }
            State::String => match ch {
                '\x07' | '\u{9c}' => State::Text,
                '\x1b' => State::End,
                _ => State::String,
            },
            State::End => {
                if ch == '\\' {
                    State::Text
                } else {
                    State::String
                }
            }
        }
    }
    out
}
pub fn output_tail(host: &impl ProcessHost, row: &Checkpoint, n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    let safe = host.redact(&plain_output(&host.redact(&row.output)));
    let start = safe.char_indices().rev().nth(n - 1).map_or(0, |p| p.0);
    safe[start..].into()
}
pub fn completion_output(host: &impl ProcessHost, row: &Checkpoint) -> Value {
    let text = output_tail(host, row, COMPLETION_OUTPUT_CHARS);
    let mut out = json!({"output":text});
    let cut = row
        .output
        .chars()
        .count()
        .saturating_sub(text.chars().count());
    if cut > 0 {
        out["output_cut"] = json!(cut)
    }
    out
}
pub fn completion_handoff(host: &impl ResultHost, row: &Checkpoint) -> Value {
    let parent = host.parent_session(row);
    let identity = if row.started_at > 0 {
        process_completion_identity(&row.key.id, &json!(row.started_at))
    } else {
        None
    };
    let mut result =
        json!({"parent_session_id":parent,"producer_identity":identity,"admission":"unknown"});
    if let (Some(parent), Some(identity)) = (parent, identity) {
        let route = &row.owner.session_key;
        let encoded = encode_completion_identity(&identity);
        if !route.is_empty()
            && host
                .matching_admissions(&parent, route, &encoded)
                .is_ok_and(|entries| entries.iter().any(|p| admits_identity(p, &encoded)))
        {
            result["admission"] = json!("recorded")
        }
    }
    result
}
fn index(host: &impl ResultHost) -> RegistryResult<Vec<(String, u64)>> {
    let mut files = host.result_index()?;
    files.retain(|(id, _)| valid_id(id));
    files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    Ok(files)
}
pub fn save_completed_result(host: &mut impl ResultHost, row: &Checkpoint) -> RegistryResult<()> {
    if !row.owner.sandbox_key.is_empty() {
        return Ok(());
    }
    if row.running() {
        return Err("running process has no terminal result");
    }
    let record = encode(host, row)?;
    let path = result_dir(host.profile_home()).join(format!("{}.json", row.key.id));
    let old = host.read_record(&path)?;
    if let Some(bytes) = &old {
        let v: Value = serde_json::from_slice(bytes).map_err(|_| "invalid retained result")?;
        let prior = decode(host, &v, true)?;
        if prior.key != row.key
            || prior.owner != row.owner
            || prior.started_at != row.started_at
            || (prior.consumed && !row.consumed)
        {
            return Err("retained result conflict");
        }
    }
    let next = serde_json::to_vec(&record).map_err(|_| "result encoding failed")?;
    if !host.compare_replace(&path, old.as_deref(), Some(&next))? {
        return Err("concurrent result update");
    }
    let cutoff = host.now().saturating_sub(RESULT_RETENTION_SECONDS);
    for (n, (id, modified)) in index(host)?.into_iter().enumerate() {
        if modified < cutoff || n >= MAX_RETAINED_RESULTS {
            host.prune_if_unchanged(&id, modified)?;
        }
    }
    Ok(())
}
pub fn owns_result(host: &impl ProcessHost, current: &str, parent: &str) -> bool {
    !current.is_empty()
        && !parent.is_empty()
        && (current == parent || host.is_continuation(parent, current))
}
pub fn continued_result(
    receipt: &Checkpoint,
    row: &Checkpoint,
    parent: &str,
    current: &str,
    caller: &Caller,
) -> bool {
    !parent.is_empty()
        && !current.is_empty()
        && !row.running()
        && !receipt.running()
        && row.key == receipt.key
        && row.started_at == receipt.started_at
        && row.owner.sandbox_key == caller.sandbox_key
        && receipt.owner.sandbox_key == caller.sandbox_key
        && ((caller.task_id == current
            && row.owner.task_id == parent
            && receipt.owner.task_id == parent)
            || (caller.session_key == current
                && row.owner.session_key == parent
                && receipt.owner.session_key == parent))
}
pub fn load_completed_results(
    host: &impl ResultHost,
    caller: &Caller,
    prefix: &str,
) -> RegistryResult<BTreeMap<String, Checkpoint>> {
    let mut out = BTreeMap::new();
    if !caller.identified() || !caller.sandbox_key.is_empty() {
        return Ok(out);
    }
    let Some(current) = host.session_id(caller) else {
        return Ok(out);
    };
    let cutoff = host.now().saturating_sub(RESULT_RETENTION_SECONDS);
    for (id, modified) in index(host)?.into_iter().take(MAX_RETAINED_RESULTS) {
        if modified < cutoff || !id.starts_with(prefix) {
            continue;
        }
        let path = result_dir(host.profile_home()).join(format!("{id}.json"));
        let Some(bytes) = host.read_record(&path)? else {
            continue;
        };
        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        if v["id"] != id
            || !v["parent_session_id"]
                .as_str()
                .is_some_and(|p| owns_result(host, &current, p))
        {
            continue;
        }
        let Ok(row) = decode(host, &v, true) else {
            continue;
        };
        if row.key.id == id && session_action_allowed(host, &row, caller) {
            out.insert(id, row);
        }
    }
    Ok(out)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        parent_session_id,
    }
}

crate::native::inputs::required! {
    Record {
        command,
        id,
        output,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Record {
        sandbox_key => "",
    }
}

crate::native::inputs::assign! {
    Record {
        set_command ["command"],
        set_output ["output"],
    }
    Result {
        set_admission ["admission"] => "recorded",
    }
}
