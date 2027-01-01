use super::{
    registry::{Check, Key, Registry, State},
    spawn::SpawnPlan,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub fn units_of(tasks: &[Value], independent: bool) -> Vec<Vec<usize>> {
    if tasks.is_empty() {
        return vec![];
    }
    if !independent {
        return vec![(0..tasks.len()).collect()];
    }
    let mut groups = BTreeMap::new();
    let mut units: Vec<Vec<usize>> = vec![];
    for (idx, t) in tasks.iter().enumerate() {
        let key = match &t["group"] {
            Value::Null => None,
            Value::String(s) if s.is_empty() => None,
            Value::String(s) => Some(s.clone()),
            v => Some(v.to_string()),
        };
        let target = if let Some(group) = key {
            *groups.entry(group).or_insert(units.len())
        } else {
            units.len()
        };
        if target == units.len() {
            units.push(vec![])
        }
        units[target].push(idx)
    }
    units
}
pub struct Batch {
    tasks: BTreeMap<usize, Key>,
    results: BTreeMap<usize, Value>,
}
impl Batch {
    pub fn new(plans: &[SpawnPlan]) -> Check<Self> {
        let mut tasks = BTreeMap::new();
        let mut ids = BTreeSet::new();
        let first = plans.first().ok_or("empty batch")?;
        for p in plans {
            if p.key.owner != first.key.owner
                || !p.key.valid()
                || !ids.insert(&p.key.id)
                || tasks.insert(p.task_index, p.key.clone()).is_some()
            {
                return Err("duplicate or invalid task");
            }
        }
        Ok(Self {
            tasks,
            results: BTreeMap::new(),
        })
    }
    pub fn settle(&mut self, registry: &Registry, key: &Key, summary: &str) -> Check<()> {
        let r = registry.lookup(key)?;
        if self.tasks.get(&r.task_index) != Some(key)
            || r.state.active()
            || self.results.contains_key(&r.task_index)
        {
            return Err("unexpected task completion");
        }
        let status = match r.state {
            State::Completed => "completed",
            State::Cancelled => "cancelled",
            State::Resumable => "interrupted",
            _ => "error",
        };
        self.results.insert(r.task_index,json!({"task_index":r.task_index,"subagent_id":key.id,"status":status,"summary":summary}));
        Ok(())
    }
    pub fn missing(&self) -> Vec<usize> {
        self.tasks
            .keys()
            .filter(|i| !self.results.contains_key(*i))
            .copied()
            .collect()
    }
    pub fn aggregate(&self) -> Option<Value> {
        if self.tasks.len() != self.results.len() {
            return None;
        }
        let results: Vec<_> = self.results.values().collect();
        let status = if results.iter().all(|r| r["status"] != "completed") {
            "error"
        } else {
            "completed"
        };
        Some(json!({"status":status,"results":results}))
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        duration_seconds => 0,
        error,
        failure_reason,
        not_started,
        schema_valid,
        status,
        task_index,
    }
    Record {
        agent,
        start_claimed,
        status,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Summary {
        api_call_count => 0,
        current_tool,
        last_activity_ts,
    }
}

crate::native::inputs::required! {
    Dispatch {
        delegation_id,
        error,
    }
    Entry {
        error,
        task_index,
    }
    Refusal {
        error,
    }
    Routing {
        origin_session_id,
        origin_ui_session_id,
        parent_session_id,
        session_key,
    }
    Task {
        goal,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Dispatch {
        error,
        reason,
        status,
    }
    Refusal {
        error => "rejected",
        reason,
    }
}

crate::native::inputs::edits! {
    Entry {
        pop_child_role remove ["_child_role"] => null,
    }
}

crate::native::inputs::assign! {
    Combined {
        set_delegation_id ["delegation_id"],
        set_group ["group"],
        set_live_transcripts ["live_transcripts"],
        set_process_notes ["process_notes"],
    }
    Entry {
        set_live_transcript ["live_transcript"],
        set_reason ["reason"],
        set_subagent_id ["subagent_id"],
    }
    Payload {
        set_control_hint ["control_hint"],
        set_inline_results ["inline_results"],
        set_live_transcripts ["live_transcripts"],
        set_live_transcripts_hint ["live_transcripts_hint"],
        set_refused ["refused"],
        set_subagent_ids ["subagent_ids"],
        set_units ["units"],
    }
    Result {
        set_note ["note"],
    }
}

crate::native::inputs::checks! {
    Dispatch {
        status_is_dispatched ["status"] eq => "dispatched",
    }
    Entry {
        has_not_started ["not_started"] truthy,
        schema_valid_is_false ["schema_valid"] eq => false,
    }
    Record {
        has_start_claimed ["start_claimed"] truthy,
        status_is_queued ["status"] eq => "queued",
    }
}
