//! Authorized transcript reads in a pinned SQLite snapshot.
use super::session_transcript_rows::{page_handoffs, ROW_KIND_MESSAGE};
use crate::persistence::sqlite::conversation::_store::{
    sql_common::{in_one_read, resume_lineage_ids},
    stored_reads::{display_generations, transcript_cursor_state},
    uid_projection::id,
};
use rusqlite::{Connection, Error, Result};
use serde_json::{json, Value};

pub const MAX_PAGE_ROWS: usize = 500;
pub const PAGE_BYTES: usize = 2 * 1024 * 1024;
const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn encode_cursor(payload: Value) -> String {
    let mut out = String::new();
    let (mut bits, mut acc) = (0usize, 0u32);
    for b in payload.to_string().bytes() {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            out.push(ALPHABET[((acc >> bits) & 63) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (6 - bits)) & 63) as usize] as char);
    }
    out
}
fn uint(v: &Value) -> bool {
    v.as_i64().is_some_and(|n| n >= 0)
}
fn decode_cursor(s: &str, params: &Value, order: &str) -> Result<Value> {
    if s.len() > 1024 || s.len() % 4 == 1 {
        return Err(Error::InvalidQuery);
    }
    let mut bytes = vec![];
    let (mut bits, mut acc) = (0usize, 0u32);
    for b in s.bytes() {
        acc = (acc << 6)
            | ALPHABET
                .iter()
                .position(|v| *v == b)
                .ok_or(Error::InvalidQuery)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
        }
    }
    if bits > 0 && acc & ((1 << bits) - 1) != 0 {
        return Err(Error::InvalidQuery);
    }
    let mut v: Value = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidQuery)?;
    if v[0] == "t3" && v.as_array().map(Vec::len) == Some(8) {
        v[0] = json!("t4");
        v.as_array_mut()
            .ok_or(Error::InvalidQuery)?
            .push(Value::Null);
    }
    let key = v[4].as_array().ok_or(Error::InvalidQuery)?;
    if v.as_array().map(Vec::len) != Some(9)
        || v[0] != "t4"
        || v[1] != params["session_id"]
        || v[2] != params["subagent_id"]
        || v[3] != order
        || !(v[8].is_null() || v[8].is_boolean())
        || !(matches!(key.len(), 2 | 3) || (key.is_empty() && order == "oldest"))
        || !key.iter().all(uint)
        || (key.len() == 3 && key[2] == 0)
    {
        return Err(Error::InvalidQuery);
    }
    let segment = v[5].as_str().is_some_and(|s| !s.is_empty());
    if order == "oldest" {
        if !segment
            || !uint(&v[6])
            || !v[7]
                .as_array()
                .is_some_and(|a| a.len() == 3 && a.iter().all(uint))
        {
            return Err(Error::InvalidQuery);
        }
    } else if !v[6].is_null() || !v[7].is_null() || !(v[5].is_null() || (v[8] == false && segment))
    {
        return Err(Error::InvalidQuery);
    }
    Ok(v)
}
pub fn transcript_params(params: &Value) -> Result<(usize, &str, bool)> {
    let obj = params.as_object().ok_or(Error::InvalidQuery)?;
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "session_id"
                | "profile"
                | "subagent_id"
                | "cursor"
                | "limit"
                | "order"
                | "inline_images"
        )
    }) || params["session_id"].as_str().is_none_or(str::is_empty)
        || !(params["subagent_id"].is_null()
            || params["subagent_id"]
                .as_str()
                .is_some_and(|s| !s.is_empty()))
        || !(params["cursor"].is_null() || params["cursor"].is_string())
    {
        return Err(Error::InvalidQuery);
    }
    let limit = match obj.get("limit") {
        None => 100,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_PAGE_ROWS as u64).contains(n))
            .ok_or(Error::InvalidQuery)? as usize,
    };
    let order = match obj.get("order") {
        None => "oldest",
        Some(v) => v
            .as_str()
            .filter(|s| matches!(*s, "latest" | "oldest"))
            .ok_or(Error::InvalidQuery)?,
    };
    let images = match obj.get("inline_images") {
        None => false,
        Some(v) => v.as_bool().ok_or(Error::InvalidQuery)?,
    };
    Ok((limit, order, images))
}
fn bounded(message: &Value, budget: usize) -> Value {
    let mut kept = json!({"truncated":true});
    for key in [
        "row_kind",
        "role",
        "timestamp",
        "row_id",
        "display_kind",
        "name",
        "tool_call_id",
        "compacted_messages",
    ] {
        if !message[key].is_null() && message[key].to_string().len() < 4096 {
            kept[key] = message[key].clone();
        }
    }
    let text = message["text"]
        .as_str()
        .or_else(|| message["content"].as_str())
        .unwrap_or("");
    let mut n = text.chars().count().min(budget);
    loop {
        kept["text"] = json!(text.chars().take(n).collect::<String>());
        if n == 0 || kept.to_string().len() <= budget {
            return kept;
        }
        n /= 2;
    }
}

/// Use an authenticated target and lineage. The supplied display projection applies host media policy.
pub(crate) fn read_transcript(
    db: &Connection,
    target: &str,
    lineage: &[String],
    params: &Value,
    summary: impl Fn(&Value) -> Option<Value>,
    project: impl Fn(Value) -> Option<Value>,
) -> Result<Value> {
    let (limit, order, _images) = transcript_params(params)?;
    let latest = order == "latest";
    let whole = lineage.len() > 1;
    let held = params["cursor"]
        .as_str()
        .map(|s| decode_cursor(s, params, order))
        .transpose()?
        .unwrap_or_default();
    let mut through = held[6].as_i64().unwrap_or_default();
    let holds = held[8] == whole
        && (if latest {
            whole || held[5] == target
        } else {
            held[5] == target
                && held[7] == json!(transcript_cursor_state(db, target, through, lineage)?)
        });
    if !holds {
        through = 0;
    }
    let after = if holds { held[4].clone() } else { json!([]) };
    let segments = if whole {
        lineage.to_vec()
    } else {
        vec![target.to_owned()]
    };
    let (rows, slots): (Vec<_>, Vec<_>) = display_generations(db, &segments)?.into_iter().unzip();
    let handoffs = page_handoffs(db, &rows, &segments, summary)?;
    let mut items = vec![];
    for (i, group) in handoffs.iter().enumerate() {
        for slot in 0..=group.len() {
            items.push((i, slot));
        }
    }
    if latest {
        items.reverse();
    }
    if let Some(edge) = after[1].as_i64() {
        let exact = slots.iter().position(|v| *v == edge);
        let sent = after[2].as_u64().map(|n| n as usize);
        items.retain(|&(i, slot)| {
            if Some(i) == exact {
                return sent.is_some_and(|s| if latest { slot < s } else { slot >= s });
            }
            let cmp = exact.map_or_else(|| slots[i].cmp(&edge), |j| i.cmp(&j));
            if latest {
                cmp.is_lt()
            } else {
                cmp.is_gt()
            }
        });
    }
    let mut out = vec![];
    let mut key = after;
    let mut used = 2usize;
    let mut consumed = 0usize;
    let mut prev_tool = false;
    for &(i, slot) in &items {
        let message = &rows[i];
        let is_message = slot == handoffs[i].len();
        let tool = is_message && message["role"] == "tool";
        if !out.is_empty()
            && consumed >= limit
            && (consumed >= limit + 64 || !(if latest { prev_tool } else { tool }))
        {
            break;
        }
        let display = if is_message {
            project(message.clone())
                .filter(Value::is_object)
                .map(|mut row| {
                    row["row_kind"] = json!(ROW_KIND_MESSAGE);
                    if row["row_id"].is_null() {
                        row["row_id"] = json!(id(message));
                    }
                    row
                })
        } else {
            Some(handoffs[i][slot].clone())
        };
        if let Some(mut view) = display {
            let mut size = view.to_string().len() + 1;
            if size + used > PAGE_BYTES {
                if !out.is_empty() {
                    break;
                }
                view = bounded(&view, PAGE_BYTES - 3);
                size = view.to_string().len() + 1;
            }
            used += size;
            out.push(view);
        }
        through = through.max(id(message).unwrap_or(0));
        let partial = if latest {
            slot
        } else if is_message {
            0
        } else {
            slot + 1
        };
        key = if partial == 0 {
            json!([slots[i], slots[i]])
        } else {
            json!([slots[i], slots[i], partial])
        };
        consumed += 1;
        prev_tool = tool;
    }
    if latest {
        out.reverse();
    }
    let next = if latest && consumed == items.len() {
        None
    } else {
        let segment = if latest && whole {
            Value::Null
        } else {
            json!(target)
        };
        let state = if latest {
            Value::Null
        } else {
            json!(transcript_cursor_state(db, target, through, lineage)?)
        };
        Some(encode_cursor(json!([
            "t4",
            params["session_id"],
            params["subagent_id"],
            order,
            key,
            segment,
            (!latest).then_some(through),
            state,
            whole
        ])))
    };
    if next.as_ref().is_some_and(|c| c.len() > 1024) {
        return Err(Error::InvalidQuery);
    }
    Ok(json!({"session_id":params["session_id"],"rows":out,"next_cursor":next,"reset":!holds}))
}

pub fn transcript(
    db: &Connection,
    params: &Value,
    authorize: impl FnOnce(&str) -> Option<String>,
    summary: impl Fn(&Value) -> Option<Value>,
    project: impl Fn(Value) -> Option<Value>,
) -> Result<Value> {
    transcript_params(params)?;
    if !params["subagent_id"].is_null() {
        return Err(Error::InvalidQuery);
    }
    let target = authorize(params["session_id"].as_str().ok_or(Error::InvalidQuery)?)
        .ok_or(Error::InvalidQuery)?;
    in_one_read(db, |db| {
        let lineage = resume_lineage_ids(db, &target)?;
        read_transcript(db, &target, &lineage, params, summary, project)
    })
}

crate::native::inputs::fields! {
    Message {
        content,
        message_uid,
    }
    Params {
        cursor,
        inline_images => false,
        limit => 100,
        order => "oldest",
        session_id,
        subagent_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        id,
    }
    Row {
        role,
        tool_call_id,
        tool_call_uid ["_tool_call_uid"],
        tool_calls,
    }
}

pub const CURSOR_MAX_CHARS: usize = 1024;

crate::native::inputs::required! {
    Held {
        key,
        segment,
        state,
        through,
        whole,
    }
    Params {
        session_id,
    }
    Row {
        tool_call_id,
    }
}

crate::native::inputs::assign! {
    Kept {
        set_truncated ["truncated"] => true,
    }
}

crate::native::inputs::checks! {
    Row {
        has_tool_call_id ["tool_call_id"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_tool ["role"] eq => "tool",
    }
}

use super::{
    session_contract::AuthorityRefusal,
    session_controls::{denied, invalid, text, AuthorityConnection, ControlResult},
    session_transcript_rows::display_row,
    session_transcript_subagent::{stored_child_session, unavailable},
};
use crate::{
    agent::compaction::ui::display::compaction_summary,
    persistence::sqlite::conversation::_store::messages::display_read_fits,
    tui_gateway::{contracts::registry::v1, method_ctx::Handler},
};

/// The host resolves the logical reference without attaching a viewer. Pin
/// the route and the effective reader for the entire read, including retries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadBinding {
    pub profile: String,
    pub subject: String,
    pub logical: String,
    pub target: String,
    pub generation: u64,
    pub running: bool,
    pub inline_images: bool,
}
pub trait TranscriptHost {
    fn resolve_read(
        &self,
        a: &AuthorityConnection,
        logical: &str,
        subagent: Option<&str>,
    ) -> ControlResult<ReadBinding>;
    /// Check every physical segment, including previous compression
    /// generations, against the effective reader and the current lease.
    fn readable(&self, db: &Connection, binding: &ReadBinding, segment: &str) -> bool;
}
pub struct WithTranscripts<'a, H, O> {
    pub host: &'a mut H,
    pub owner: &'a O,
    pub db: &'a Connection,
}

fn storage_error(_: Error) -> AuthorityRefusal {
    AuthorityRefusal::new("transcript_unavailable")
}

impl<H, O: TranscriptHost> WithTranscripts<'_, H, O> {
    fn snapshot(
        &self,
        db: &Connection,
        b: &ReadBinding,
        p: &Value,
        sub: Option<&str>,
        images: bool,
    ) -> ControlResult {
        let allowed = |s: &String| self.owner.readable(db, b, s);
        if !allowed(&b.target) {
            return Err(denied());
        }
        let parents = resume_lineage_ids(db, &b.target).map_err(storage_error)?;
        if !parents.iter().all(allowed) {
            return Err(denied());
        }
        let mut chain = if let Some(child) = sub {
            let Some(ids) = stored_child_session(db, child, &parents).map_err(storage_error)?
            else {
                return Ok(unavailable(&b.logical, child, b.running));
            };
            if !ids.iter().all(allowed) {
                return Err(denied());
            }
            ids
        } else {
            parents
        };
        let target = chain.last().ok_or_else(denied)?.clone();
        let fits = |ids: &[String]| {
            display_read_fits(db, ids, 16384, 32 * 1024 * 1024).map_err(storage_error)
        };
        // Oversized rotated histories fall back to the live segment. The
        // cursor scope bit forces a reset on either side of this transition.
        if !fits(&chain)? {
            if chain.len() == 1 || !fits(std::slice::from_ref(&target))? {
                return Err(AuthorityRefusal::new("transcript_too_large"));
            }
            chain = vec![target.clone()];
        }
        let mut page = read_transcript(db, &target, &chain, p, compaction_summary, |row| {
            display_row(row, images)
        })
        .map_err(storage_error)?;
        if let Some(child) = sub {
            page["subagent_id"] = json!(child);
            page["child_session_id"] = json!(target);
            page["running"] = json!(b.running);
            page["available"] = json!(true);
        }
        Ok(page)
    }
}
impl<H: Handler, O: TranscriptHost> Handler for WithTranscripts<'_, H, O> {
    fn downstream(&self) -> Option<&dyn Handler> {
        Some(self.host)
    }
    fn downstream_mut(&mut self) -> Option<&mut dyn Handler> {
        Some(self.host)
    }
    fn owns(&self, a: &AuthorityConnection, sid: &str) -> bool {
        self.host.owns(a, sid)
    }
    fn stored_transcript(&self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        a.authorize("session:read", p)?;
        let spec = v1("session.transcript").ok_or_else(invalid)?;
        spec.check_input(p).map_err(|_| invalid())?;
        let (_, order, images) = transcript_params(p).map_err(|_| invalid())?;
        let logical = text(&p["session_id"])?;
        let sub = p["subagent_id"].as_str();
        if logical.len() > 256 || sub.is_some_and(|s| s.trim().is_empty() || s.len() > 256) {
            return Err(invalid());
        }
        if let Some(cursor) = p["cursor"].as_str() {
            decode_cursor(cursor, p, order).map_err(|_| invalid())?;
        }
        let b = self.owner.resolve_read(a, logical, sub)?;
        if b.logical != logical
            || b.profile != a.profile()
            || b.subject != a.subject()
            || b.target.trim().is_empty()
            || (images && !b.inline_images)
        {
            return Err(denied());
        }
        let result = in_one_read(self.db, |db| Ok(self.snapshot(db, &b, p, sub, images)))
            .map_err(storage_error)??;
        if self.owner.resolve_read(a, logical, sub)? != b {
            return Err(denied());
        }
        spec.check_output(&result)
            .map_err(|_| AuthorityRefusal::new("invalid_result"))?;
        Ok(result)
    }
}
