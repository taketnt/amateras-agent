//! Session operations are scoped to one plugin activation and profile.
//! Hosts must enforce ownership within the read or write transaction. Display pages
//! carry public compaction, steer, skill and withheld-prompt projections only.
use super::services::{Service, Services};
use crate::persistence::conversation::sessions::INTERNAL_LISTING_SOURCES;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const MAX_ROWS: usize = 100;
const SCAN_PAGE: usize = 20;
type Result<T> = std::result::Result<T, &'static str>;

fn window(limit: usize) -> Result<()> {
    if (1..=MAX_ROWS).contains(&limit) {
        Ok(())
    } else {
        Err("limit must be between 1 and 100")
    }
}

fn project(row: &Value, fields: &[&str]) -> Value {
    let mut out = json!({});
    for &field in fields {
        out[field] = row[field].clone();
    }
    out
}

fn info(row: &Value, preview: bool) -> Value {
    let mut out = project(
        row,
        &[
            "session_id",
            "source",
            "title",
            "model",
            "started_at",
            "last_active",
            "message_count",
            "parent_session_id",
            "ended_at",
        ],
    );
    for key in ["tool_call_count", "transcript_revision"] {
        out[key] = json!(row[key].as_u64().unwrap_or_default());
    }
    out["preview"] = if preview {
        row["preview"].clone()
    } else {
        Value::Null
    };
    if !row["lineage_root_id"].is_null() && row.get("tip_parent_id").is_some() {
        out["parent_session_id"] = row["tip_parent_id"].clone();
    }
    out
}

fn text(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["type"] == "text")
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn message(row: &Value) -> Value {
    let mut out = project(row, &["role", "timestamp", "tool_name"]);
    out["text"] = json!(text(&row["content"]));
    out["message_id"] = match &row["id"] {
        Value::Number(n) => json!(n.to_string()),
        Value::String(s) => json!(s),
        _ => row["message_id"].clone(),
    };
    out
}

fn shown(row: &Value) -> Option<Value> {
    if row["role"] == "session_meta" || row["display_kind"] == "hidden" {
        return None;
    }
    let mut m = message(row);
    if row["role"] == "user" {
        if m["text"].as_str()?.trim_start().starts_with("[System:") {
            return None;
        }
        for key in ["skill_text", "steer_text", "withheld_text"] {
            if let Some(s) = row[key].as_str().filter(|s| !s.is_empty()) {
                m["text"] = json!(s);
                break;
            }
        }
    }
    let media = row["content"]
        .as_array()
        .is_some_and(|a| a.iter().any(|p| p.is_object() && p["type"] != "text"));
    if m["text"].as_str()?.trim().is_empty() && !media && row["role"] != "tool" {
        return None;
    }
    Some(m)
}

#[derive(Default)]
pub struct Filters<'a> {
    pub sources: Option<&'a [&'a str]>,
    pub exclude_sources: &'a [&'a str],
    pub include_archived: bool,
    pub include_hidden: bool,
    pub include_internal: bool,
    pub include_preview: bool,
}

pub struct HostSessions<'a>(pub Services<'a>);

impl<'a> HostSessions<'a> {
    fn call(&self, op: &str, mut args: Value) -> Result<Value> {
        args["op"] = json!(op);
        self.0.invoke(Service::Sessions, &args)
    }

    fn owned(&self, id: &str) -> Result<bool> {
        let v = self.call("owns_session", json!({"session_id":id}))?;
        Ok(!id.is_empty() && v == true)
    }

    pub fn get(&self, id: &str) -> Result<Option<Value>> {
        let row = self.call("get", json!({"session_id":id,"owned_only":true}))?;
        Ok((row["session_id"] == id && row["owned"] == true).then(|| info(&row, false)))
    }

    fn segments(&self, id: &str, resume: bool) -> Result<Vec<String>> {
        if !self.owned(id)? {
            return Ok(Vec::new());
        }
        let args = json!({"session_id":id,"resume":resume});
        let ids: Vec<String> = serde_json::from_value(self.call("lineage", args)?)
            .map_err(|_| "invalid session lineage")?;
        let mut result = Vec::new();
        for sid in ids {
            if self.owned(&sid)? {
                result.push(sid);
            } else if resume {
                return Ok(Vec::new());
            }
        }
        Ok(result)
    }

    pub fn lineage(&self, id: &str) -> Result<Vec<String>> {
        self.segments(id, false)
    }

    pub fn list_sessions(
        &self,
        limit: usize,
        offset: usize,
        filters: &Filters<'_>,
    ) -> Result<Vec<Value>> {
        self.0.ensure_active()?;
        window(limit)?;
        if filters.sources.is_some_and(|s| s.is_empty()) {
            return Ok(Vec::new());
        }
        let mut exclude = filters.exclude_sources.to_vec();
        if !filters.include_internal {
            exclude.extend_from_slice(INTERNAL_LISTING_SOURCES);
        }
        let args = json!({
            "limit":limit,"offset":offset,"order":"last_active","compact_rows":true,
            "sources":filters.sources,"exclude_sources":exclude,
            "include_archived":filters.include_archived,"include_hidden":filters.include_hidden,
            "include_preview":filters.include_preview,"owned_only":true,
        });
        let rows = self.call("list", args)?;
        Ok(rows
            .as_array()
            .ok_or("invalid session list")?
            .iter()
            .filter(|r| {
                let source = r["source"].as_str().unwrap_or_default();
                r["owned"] == true
                    && !exclude.contains(&source)
                    && filters.sources.is_none_or(|s| s.contains(&source))
                    && (filters.include_archived || r["archived"] != true)
                    && (filters.include_hidden || r["hidden"] != true)
            })
            .take(limit)
            .map(|r| info(r, filters.include_preview))
            .collect())
    }

    pub fn transcript(
        &self,
        id: &str,
        limit: Option<usize>,
        offset: usize,
        view: &str,
    ) -> Result<Vec<Value>> {
        if let Some(n) = limit {
            window(n)?;
        }
        if !matches!(view, "display" | "active") {
            return Err("unknown transcript view");
        }
        if !self.owned(id)? {
            return Ok(Vec::new());
        }
        let args = json!({
            "session_id":id,"limit":limit,"offset":offset,"view":view,
            "latest":offset > 0 || limit.is_some(),"owned_only":true,
        });
        let rows = self.call("transcript", args)?;
        Ok(rows
            .as_array()
            .ok_or("invalid transcript")?
            .iter()
            .map(message)
            .collect())
    }

    fn newest(&self, id: &str, roles: Option<&[&str]>, lineage: bool) -> Result<Option<Value>> {
        let mut limit = if roles.is_none() { 1 } else { SCAN_PAGE };
        let cut = roles.is_some_and(|r| !r.contains(&"tool")).then_some(1);
        let mut cursor = Value::Null;
        let mut seen = BTreeSet::new();
        loop {
            let args = json!({
                "session_id":id,"limit":limit,"view":"display","latest":true,
                "include_lineage":lineage,"tool_preview_chars":cut,"before_cursor":cursor,
                "owned_only":true,
            });
            let page = self.call("transcript_page", args)?;
            let rows = page["rows"].as_array().ok_or("invalid transcript page")?;
            for row in rows.iter().rev() {
                let role = row["role"].as_str().unwrap_or_default();
                if roles.is_none_or(|r| r.contains(&role)) {
                    if let Some(m) = shown(row) {
                        return Ok(Some(m));
                    }
                }
            }
            cursor = page["next_cursor"].clone();
            if cursor.is_null() {
                return Ok(None);
            }
            if !seen.insert(cursor.to_string()) {
                return Err("repeated transcript cursor");
            }
            limit = SCAN_PAGE;
        }
    }

    pub fn last_messages(&self, ids: &[&str], roles: Option<&[&str]>) -> Result<Value> {
        self.0.ensure_active()?;
        let wanted: BTreeSet<_> = ids.iter().copied().collect();
        if wanted.len() > MAX_ROWS {
            return Err("at most 100 distinct sessions");
        }
        let mut out = json!({});
        if roles.is_some_and(|r| r.is_empty()) {
            return Ok(out);
        }
        for id in wanted {
            if self.owned(id)? {
                let mut found = self.newest(id, roles, false)?;
                if found.is_none() && self.segments(id, true)?.len() >= 2 {
                    found = self.newest(id, roles, true)?;
                }
                if let Some(m) = found {
                    out[id] = m;
                }
            }
        }
        Ok(out)
    }

    pub fn usage(&self, id: &str) -> Result<Option<Value>> {
        if !self.owned(id)? {
            return Ok(None);
        }
        let row = self.call("usage", json!({"session_id":id,"owned_only":true}))?;
        if row["session_id"] != id {
            return Ok(None);
        }
        let mut out = project(&row, &["session_id", "model", "api_calls"]);
        for k in ["input", "output", "cache_read", "cache_write", "reasoning"] {
            out[format!("{k}_tokens")] = json!(row[k].as_u64().unwrap_or_default());
        }
        Ok(Some(out))
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Value>> {
        self.0.ensure_active()?;
        window(limit)?;
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let args = json!({
            "query":query,"limit":limit,"exclude_sources":INTERNAL_LISTING_SOURCES,
            "owned_only":true,
        });
        let rows = self.call("search", args)?;
        Ok(rows
            .as_array()
            .ok_or("invalid search result")?
            .iter()
            .filter(|r| {
                r["owned"] == true
                    && !INTERNAL_LISTING_SOURCES.contains(&r["source"].as_str().unwrap_or_default())
            })
            .take(limit)
            .map(|r| project(r, &["session_id", "role", "snippet", "timestamp"]))
            .collect())
    }

    pub fn delete(&self, id: &str) -> Result<Vec<String>> {
        if !self.owned(id)? {
            return Ok(Vec::new());
        }
        let args = json!({
            "session_id":id,"refuse_guarded":true,"owned_only":true,"cleanup_media":true,
        });
        serde_json::from_value(self.call("delete", args)?).map_err(|_| "invalid deletion result")
    }

    pub fn identity(&self) -> Result<Value> {
        let v = self.call("identity", json!({}))?;
        let mut out = project(&v, &["key", "platform"]);
        let p = v["platform"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let origin = &v["origin"];
        out["origin"] = if matches!(
            p.as_str(),
            "slack" | "msteams" | "teams" | "google_chat" | "googlechat" | "line" | "a2a"
        ) && origin["chat_id"].as_str().is_some_and(|s| !s.is_empty())
        {
            let mut fields = project(
                origin,
                &["chat_id", "chat_type", "thread_id", "user_id", "user_name"],
            );
            fields["platform"] = v["platform"].clone();
            fields
        } else {
            Value::Null
        };
        Ok(out)
    }

    pub fn facts(&self, include_subprocesses: bool) -> Result<Value> {
        let args = json!({"include_subprocesses":include_subprocesses});
        let v = self.call("facts", args)?;
        Ok(project(
            &v,
            &[
                "source",
                "platform",
                "fork_origin",
                "turn_origin",
                "turn_client",
                "viewers",
                "webhook_delivery_platforms",
                "in_delegated_child",
                "kanban_task_id",
            ],
        ))
    }

    pub fn cli_prefix(&self) -> Result<Value> {
        self.0.cli_prefix()
    }

    pub fn post(&self, text: &str) -> Result<PostedMessage<'a>> {
        let v = self.call("post", json!({"text":text}))?;
        PostedMessage::from_reply(self.0, v)
    }

    pub fn ask(&self, question: &str, choices: &[Value]) -> Result<Option<String>> {
        let offered: Vec<_> = choices
            .iter()
            .map(|v| project(v, &["value", "label", "description"]))
            .collect();
        let args = json!({"question":question,"choices":offered});
        serde_json::from_value(self.call("ask", args)?).map_err(|_| "invalid answer")
    }

    pub fn inject(&self, text: &str) -> Result<bool> {
        self.call("inject", json!({"text":text,"bound_session_only":true}))?
            .as_bool()
            .ok_or("invalid injection response")
    }
}

/// Opaque handle. Host validation binds the receipt to the message, profile,
/// activation, chat, session and thread before an authorized edit.
pub struct PostedMessage<'a> {
    services: Services<'a>,
    id: Option<String>,
    receipt: String,
    pub ok: bool,
    pub error: Option<String>,
}

impl<'a> PostedMessage<'a> {
    fn from_reply(services: Services<'a>, v: Value) -> Result<Self> {
        let ok = v["ok"].as_bool().ok_or("invalid message receipt")?;
        let id = match &v["message_id"] {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        };
        Ok(Self {
            services,
            id,
            receipt: v["receipt"].as_str().unwrap_or_default().to_owned(),
            ok,
            error: v["error"].as_str().map(String::from),
        })
    }

    pub fn message_id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    pub fn edit(&self, text: &str) -> Result<Self> {
        self.services.ensure_active()?;
        if !self.ok || self.id.is_none() || self.receipt.is_empty() {
            return Err("not_owned");
        }
        let args = json!({
            "op":"edit","message_id":self.id,"receipt":self.receipt,"text":text,
        });
        Self::from_reply(
            self.services,
            self.services.invoke(Service::Sessions, &args)?,
        )
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        type_field ["type"],
    }
    Result {
        error,
        message_id,
        ok,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        error,
        message_id,
        ok,
        origin,
        receipt => "",
    }
}

crate::native::inputs::required! {
    Part {
        text,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Part {
        text ["text"],
    }
    Roles {
        tool ["tool"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Answer {
        key || "",
    }
    Shown {
        content,
        display_kind,
    }
}

crate::native::inputs::assign! {
    Row {
        set_parent_session_id ["parent_session_id"],
    }
}

crate::native::inputs::checks! {
    Part {
        type_is_text ["type"] eq => "text",
    }
    Shown {
        display_kind_is_hidden ["display_kind"] eq => "hidden",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_messages() {
        assert!(shown(&json!({"role":"user","content":"  [System: x]"})).is_none());
        assert!(shown(&json!({"role":"assistant","content":" "})).is_none());
        assert!(shown(&json!({"role":"tool","content":""})).is_some());
        assert!(shown(&json!({"role":"user","content":[{"type":"image"}]})).is_some());
        let row = json!({"role":"user","id":2,"content":[
            {"type":"text","text":"a"},{"type":"text","text":"b"}
        ]});
        let msg = shown(&row).unwrap();
        assert_eq!(msg["text"], "a\nb");
        assert_eq!(msg["message_id"], "2");
    }

    #[test]
    fn pagination_and_projection() {
        assert!(window(0).is_err());
        assert!(window(100).is_ok());
        assert!(window(101).is_err());
        let row = json!({"session_id":"s","preview":"hidden","private":1});
        let public = info(&row, false);
        assert!(public["preview"].is_null());
        assert!(public.get("private").is_none());
        assert_eq!(public["transcript_revision"], 0);
    }
}
