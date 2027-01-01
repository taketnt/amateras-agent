//! Per-session replay, separate transcript and state cursors, and progress snapshots.
use crate::session_rules::hosted_rooms::room_tool_name;
use serde_json::{json, Value};
use std::{collections::VecDeque, sync::Mutex};
pub const REPLAY_MAX_BYTES: usize = 256 * 1024;
pub const READ_THEN_LOCK_READS: usize = 8;
const BUFFER_MAX: usize = 512;
const BUFFER_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOOL_RECORDS: usize = 32;
pub fn is_ephemeral_event(kind: &str) -> bool {
    kind.starts_with("subagent.")
        || matches!(
            kind,
            "message.delta"
                | "reasoning.delta"
                | "thinking.delta"
                | "tool.generating"
                | "tool.progress"
                | "agent.step"
                | "agent.print"
                | "reaction"
                | "reasoning.available"
                | "moa.reference"
                | "moa.progress"
                | "moa.phase"
                | "moa.aggregating"
                | "prompt.suggestion"
                | "notification.show"
                | "notification.clear"
                | "preview.restart.progress"
        )
}
#[derive(Default)]
struct Progress {
    generation: u64,
    at: f64,
    active: Vec<(String, String, f64)>,
    done: Vec<Value>,
    omitted: usize,
}
struct Frame {
    seq: u64,
    size: usize,
    params: Value,
}
pub struct SessionEvents {
    epoch: String,
    sequence: u64,
    durable_sequence: u64,
    state_sequence: u64,
    public_id: String,
    frames: VecDeque<Frame>,
    bytes: usize,
    progress: Option<Progress>,
    turn: Option<(u64, String)>,
}
impl SessionEvents {
    /// A fresh epoch must be supplied by the authority whenever a stream is created.
    pub fn new(epoch: &str) -> Result<Self, &'static str> {
        if epoch.is_empty() {
            return Err("empty replay epoch");
        }
        Ok(Self {
            epoch: epoch.into(),
            sequence: 0,
            durable_sequence: 0,
            state_sequence: 0,
            public_id: String::new(),
            frames: VecDeque::new(),
            bytes: 0,
            progress: None,
            turn: None,
        })
    }
    pub fn release(&mut self, new_epoch: &str) -> Result<(), &'static str> {
        if self.epoch == new_epoch {
            return Err("replay epoch must rotate");
        }
        *self = Self::new(new_epoch)?;
        Ok(())
    }
    pub fn watermark(&self) -> (&str, u64) {
        (&self.epoch, self.sequence)
    }
    pub fn durable_watermark(&self) -> (&str, u64) {
        (&self.epoch, self.durable_sequence)
    }
    pub fn state_watermark(&self) -> (&str, u64) {
        (&self.epoch, self.state_sequence)
    }
    pub fn set_turn(&mut self, generation: u64, turn_id: &str) {
        self.turn = Some((generation, turn_id.into()));
    }
    pub fn turn_wire_id(&self, generation: u64) -> Option<&str> {
        self.turn
            .as_ref()
            .filter(|(g, _)| *g == generation)
            .map(|(_, id)| id.as_str())
    }
    pub fn note_progress(&mut self, generation: u64, kind: &str, payload: &Value, now: f64) {
        if !now.is_finite()
            || self
                .progress
                .as_ref()
                .is_some_and(|p| p.generation > generation)
        {
            return;
        }
        if self
            .progress
            .as_ref()
            .is_none_or(|p| p.generation != generation)
        {
            self.progress = Some(Progress {
                generation,
                ..Progress::default()
            });
        }
        let Some(p) = self.progress.as_mut() else {
            return;
        };
        let id = payload["tool_id"].as_str().unwrap_or("");
        let name = payload["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("tool");
        if kind == "tool.start" {
            p.active.retain(|(k, _, _)| k != id);
            p.active.push((id.into(), name.into(), now));
        } else if kind == "tool.complete" {
            let started = p
                .active
                .iter()
                .position(|(k, _, _)| k == id)
                .map(|i| p.active.remove(i).2);
            if p.done.len() < MAX_TOOL_RECORDS {
                let mut v = json!({"name":room_tool_name(name),"status":if payload["is_error"]==true{"error"}else{"ok"}});
                if let Some(t) = started {
                    v["duration_s"] =
                        json!(((now - t).max(0.0) * 1000.0).round_ties_even() / 1000.0);
                }
                p.done.push(v);
            } else {
                p.omitted = p.omitted.saturating_add(1);
            }
        }
        p.at = now;
    }
    pub fn progress_for(&self, generation: u64) -> Value {
        let Some(p) = self
            .progress
            .as_ref()
            .filter(|p| p.generation == generation)
        else {
            return json!({});
        };
        let mut out = json!({"progress_at":p.at});
        if let Some((_, name, _)) = p.active.last() {
            out["tool"] = json!(name);
        }
        out
    }
    pub fn tool_records_for(&self, generation: u64) -> (Vec<Value>, usize) {
        self.progress
            .as_ref()
            .filter(|p| p.generation == generation)
            .map(|p| (p.done.clone(), p.omitted))
            .unwrap_or_default()
    }
    /// Return a frozen frame to the host for fan-out after the lock is released.
    pub fn publish(
        &mut self,
        session: &str,
        payload: &Value,
        kind: &str,
        execution: &Value,
    ) -> Result<Value, &'static str> {
        if session.is_empty() || kind.is_empty() {
            return Err("invalid event");
        }
        let seq = self
            .sequence
            .checked_add(1)
            .ok_or("replay epoch exhausted")?;
        let mut params = Value::Object(execution.as_object().cloned().unwrap_or_default());
        params["type"] = json!(kind);
        params["session_id"] = json!(session);
        params["payload"] = payload.clone();
        params["replay_epoch"] = json!(self.epoch);
        params["seq"] = json!(seq);
        self.public_id = session.into();
        self.sequence = seq;
        if !is_ephemeral_event(kind) {
            self.durable_sequence = seq;
            if !matches!(
                kind,
                "tool.start"
                    | "tool.complete"
                    | "todo.updated"
                    | "message.interim"
                    | "status.update"
            ) || (kind == "status.update" && payload["kind"] == "compacted")
            {
                self.state_sequence = seq;
            }
        }
        let size = params.to_string().len();
        self.frames.push_back(Frame {
            seq,
            size,
            params: params.clone(),
        });
        self.bytes = self.bytes.saturating_add(size);
        while self.frames.len() > BUFFER_MAX || self.bytes > BUFFER_BYTES {
            let Some(old) = self.frames.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(old.size);
        }
        Ok(json!({"jsonrpc":"2.0","method":"event","params":params}))
    }
    pub fn replay_gap(&self) -> Value {
        json!({"jsonrpc":"2.0","method":"event","params":{"type":"session.replay_gap","session_id":self.public_id,
            "payload":{"replay_epoch":self.epoch,"latest_seq":self.sequence}}})
    }
    pub fn since(&self, epoch: &str, sequence: u64, max_bytes: Option<usize>) -> Value {
        let mut missing = epoch != self.epoch
            || sequence > self.sequence
            || (sequence < self.sequence
                && self
                    .frames
                    .front()
                    .is_none_or(|f| f.seq > sequence.saturating_add(1)));
        let unseen = || self.frames.iter().filter(|f| f.seq > sequence);
        if !missing && max_bytes.is_some() {
            let (mut open, mut terminal, mut total) = (false, false, 0usize);
            for f in unseen() {
                total += f.size;
                match f.params["type"].as_str() {
                    Some("message.delta" | "reasoning.delta") => open = true,
                    Some("message.complete") => open = false,
                    Some("agent.terminal.output") => terminal = true,
                    _ => {}
                }
            }
            missing = total > REPLAY_MAX_BYTES && !open && !terminal;
        }
        let (mut events, mut more, mut used) = (Vec::new(), false, 0usize);
        if !missing {
            for f in unseen() {
                if max_bytes.is_some_and(|limit| {
                    limit == 0 || (!events.is_empty() && used + f.size > limit)
                }) {
                    more = true;
                    break;
                }
                let mut v = f.params.clone();
                v["session_id"] = json!(self.public_id);
                events.push(v);
                used += f.size;
            }
        }
        let mut out = json!({"events":events,"count":events.len(),"latest_seq":self.sequence,"last_sequence":self.sequence,
            "epoch":self.epoch,"replay_epoch":self.epoch,"truncated":missing,"snapshot_required":missing});
        if max_bytes.is_some() {
            out["more"] = json!(more);
        }
        out
    }
    pub fn catch_up(&self, epoch: &str, sequence: u64) -> Option<Vec<Value>> {
        let v = self.since(epoch, sequence, None);
        if v["snapshot_required"] == true {
            return None;
        }
        Some(
            v["events"]
                .as_array()?
                .iter()
                .map(|params| json!({"jsonrpc":"2.0","method":"event","params":params}))
                .collect(),
        )
    }
}
pub fn read_then_lock<T, U>(
    stream: &Mutex<SessionEvents>,
    mut read: impl FnMut() -> T,
    mut apply: impl FnMut(&mut SessionEvents, T) -> U,
) -> Result<U, &'static str> {
    for _ in 0..READ_THEN_LOCK_READS {
        let (epoch, seq) = {
            let guard = stream.lock().map_err(|_| "poisoned")?;
            (guard.epoch.clone(), guard.durable_sequence)
        };
        let facts = read();
        let mut guard = stream.lock().map_err(|_| "poisoned")?;
        if guard.durable_watermark() == (epoch.as_str(), seq) {
            return Ok(apply(&mut guard, facts));
        }
    }
    Err("overtaken")
}

crate::native::failure::named! {
    Overtaken: ["Exception"],
}

crate::native::inputs::fields! {
    Payload {
        is_error,
        kind,
        name || "",
        tool_id || "",
    }
}

crate::native::inputs::required! {
    Frame {
        params,
    }
    Progress {
        at,
        done,
        generation,
        started,
        tools,
    }
    Replay {
        events,
        snapshot_required,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Frame {
        session_id,
    }
    Progress {
        omitted => 0,
    }
}

crate::native::inputs::assign! {
    Progress {
        set_at ["at"],
        set_omitted ["omitted"],
    }
    Record {
        set_duration_s ["duration_s"],
    }
}

crate::native::inputs::checks! {
    Payload {
        kind_is_compacted ["kind"] eq => "compacted",
    }
}
