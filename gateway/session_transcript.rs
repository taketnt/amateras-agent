//! Transcript normalization, ordered retry queues and durable reads.
use crate::persistence::sqlite::conversation::_store::{
    model_config::compression_tip_on, uid_projection::resolve_uid_rows,
};
use rusqlite::{Connection, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};

pub fn transcript_append_kwargs(sid: &str, message: &Value, fallback_ts: Option<f64>) -> Value {
    let mut out = json!({"session_id":sid,"role":message.get("role").cloned().unwrap_or_else(||json!("unknown")),
        "timestamp":if message["timestamp"].is_null(){json!(fallback_ts)}else{message["timestamp"].clone()},
        "observed":message["observed"]==true || message["observed"]==1});
    for k in [
        "content",
        "tool_name",
        "tool_calls",
        "tool_call_id",
        "api_content",
        "display_kind",
        "display_metadata",
    ] {
        out[k] = message[k].clone();
    }
    for k in [
        "reasoning",
        "reasoning_content",
        "reasoning_details",
        "codex_reasoning_items",
        "codex_message_items",
    ] {
        out[k] = if message["role"] == "assistant" {
            message[k].clone()
        } else {
            Value::Null
        };
    }
    let platform = &message["platform_message_id"];
    out["platform_message_id"] = if platform.is_null() || platform == "" {
        message["message_id"].clone()
    } else {
        platform.clone()
    };
    for key in [
        "role",
        "tool_name",
        "tool_call_id",
        "reasoning",
        "reasoning_content",
        "platform_message_id",
    ] {
        if out[key].is_array() || out[key].is_object() || (out[key].is_u64() && !out[key].is_i64())
        {
            out[key] = json!(out[key].to_string());
        }
    }
    out
}
pub fn has_platform_message_id(db: &Connection, sid: &str, message_id: &str) -> Result<bool> {
    if message_id.is_empty() {
        return Ok(false);
    }
    let tip = compression_tip_on(db, sid)?;
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=? AND
        coalesce(json_extract(body,'$.platform_message_id'),json_extract(body,'$.message_id'))=?)",
        [tip.as_str(), message_id],
        |r| r.get(0),
    )
}
pub fn load_transcript(db: &Connection, sid: &str) -> Result<Vec<Value>> {
    let tip = compression_tip_on(db, sid)?;
    resolve_uid_rows(db, &tip)
}
pub fn transcript_tail_role(db: &Connection, sid: &str) -> Result<Option<String>> {
    Ok(load_transcript(db, sid)?
        .last()
        .and_then(|v| v["role"].as_str())
        .map(str::to_owned))
}

#[derive(Default)]
pub struct TranscriptQueue {
    pending: HashMap<String, VecDeque<Value>>,
    reroutes: HashMap<String, String>,
    failures: HashMap<String, usize>,
}
impl TranscriptQueue {
    pub fn follow_reroutes(&self, sid: &str) -> std::result::Result<String, &'static str> {
        let mut seen = HashSet::new();
        let mut current = sid.to_string();
        while let Some(next) = self.reroutes.get(&current) {
            if !seen.insert(current.clone()) {
                return Err("invalid_lineage");
            }
            current = next.clone();
        }
        Ok(current)
    }
    pub fn advance_compression_session(
        &mut self,
        db: &Connection,
        sid: &str,
    ) -> std::result::Result<String, String> {
        let old = self.follow_reroutes(sid)?;
        let child = compression_tip_on(db, &old).map_err(|e| e.to_string())?;
        if old != child {
            if self.follow_reroutes(&child)? == old {
                return Err("invalid_lineage".into());
            }
            let mut backlog = self.pending.remove(&old).unwrap_or_default();
            backlog.append(self.pending.entry(child.clone()).or_default());
            self.pending.insert(child.clone(), backlog);
            self.reroutes.insert(old, child.clone());
        }
        Ok(child)
    }
    /// The owner must replay durable overflow before retrying the in-memory tail.
    pub fn enqueue(
        &mut self,
        sid: &str,
        message: Value,
        mut spool: impl FnMut(&str, &Value) -> std::result::Result<(), String>,
    ) -> std::result::Result<(), String> {
        let target = self.follow_reroutes(sid)?;
        let q = self.pending.entry(target.clone()).or_default();
        q.push_back(message);
        while q.len() > 200 {
            if let Some(oldest) = q.front() {
                spool(&target, oldest)?;
            }
            q.pop_front();
        }
        Ok(())
    }
    pub fn drain(
        &mut self,
        sid: &str,
        mut append: impl FnMut(&str, &Value) -> std::result::Result<(), String>,
    ) -> std::result::Result<usize, String> {
        let target = self.follow_reroutes(sid)?;
        let queue = self.pending.entry(target.clone()).or_default();
        let mut written = 0;
        while let Some(message) = queue.front() {
            if let Err(e) = append(&target, &transcript_append_kwargs(&target, message, None)) {
                *self.failures.entry(target.clone()).or_default() += 1;
                return Err(e);
            }
            self.failures.remove(&target);
            queue.pop_front();
            written += 1;
        }
        Ok(written)
    }
    pub fn stalled(&self, sid: &str) -> bool {
        self.failures.get(sid).copied().unwrap_or_default() >= 3
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        display_kind,
        display_metadata,
        message_id,
        observed,
        platform_message_id,
        timestamp,
        tool_call_id,
        tool_calls,
        tool_name,
    }
}

crate::native::inputs::required! {
    Message {
        timestamp,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Message {
        platform_message_id_or_message_id ["platform_message_id", "message_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Message {
        role,
    }
}

crate::native::inputs::assign! {
    Message {
        set_db_row_snapshot ["_db_row_snapshot"],
        set_message_uid ["message_uid"],
        set_tool_call_uid ["_tool_call_uid"],
        set_tool_call_uids ["_tool_call_uids"],
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_assistant ["role"] eq => "assistant",
    }
}
