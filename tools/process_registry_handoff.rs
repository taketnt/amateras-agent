//! A live child can transfer up to three running processes to its direct parent.
use super::process_registry_access::Caller;
use crate::terminal_backends::process_registry::{
    Operation, ProcessHost, ProcessRegistry, RegistryResult,
};
use serde_json::{json, Value};
pub const MAX_HANDOFFS_PER_CHILD: usize = 3;
#[derive(Clone)]
pub struct Parent {
    pub owner: Caller,
    pub container_task_id: String,
    /// Host-provided lifetime identifier, unique even when a child task id is reused.
    pub child_generation: String,
}
pub fn handoff_process<H: ProcessHost>(
    registry: &mut ProcessRegistry<H>,
    caller: &Caller,
    session_id: &str,
    args: &Value,
) -> RegistryResult<Value> {
    let note = args["data"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 4096)
        .ok_or("a handoff note is required")?;
    if caller.task_id.is_empty() {
        return Err("handoff requires a live child");
    }
    let parent = registry.host.live_parent(caller).ok_or("no live parent")?;
    if parent.owner.sandbox_key != caller.sandbox_key
        || parent.owner.task_id.trim().is_empty()
        || parent.owner.task_id == caller.task_id
        || parent.child_generation.is_empty()
        || parent.container_task_id.is_empty()
    {
        return Err("invalid parent identity");
    }
    let key = (
        caller.sandbox_key.clone(),
        caller.task_id.clone(),
        parent.child_generation.clone(),
    );
    let count = registry.handoffs.get(&key).copied().unwrap_or_default();
    if count >= MAX_HANDOFFS_PER_CHILD {
        return Err("handoff cap reached");
    }
    let id = registry.resolve(caller, session_id)?;
    let current = &registry.rows[&id];
    if current.exit.is_some() || current.owner.task_id != caller.task_id {
        return Err("not a running process owned by this child");
    }
    registry.host.authorize(
        caller,
        Operation::Handoff {
            key: &current.key,
            parent: &parent,
            note,
        },
    )?;
    let mut row = current.clone();
    row.owner = parent.owner;
    row.task_id = parent.container_task_id;
    row.handoff_note = Some(registry.host.redact(note));
    row.notify_on_complete = true;
    registry
        .host
        .commit_handoff(caller, &parent.child_generation, count, &row)?;
    let result = json!({"status":"handed_off","session_id":id,"command":row.command,"note":"The parent now owns this process and receives its completion."});
    registry.handoffs.insert(key, count + 1);
    registry.wait_policy.forget(&id);
    registry.rows.insert(id, row);
    Ok(result)
}
