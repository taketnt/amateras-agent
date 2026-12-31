//! Owner-authorized shared history, export and checkpoint operations.
pub use super::session_tui_reads::context_breakdown;
use super::{
    session_ancillary::physical_target,
    session_controls::{denied, fields, invalid, AuthorityConnection, ControlResult},
    session_transcript::load_transcript,
};
use crate::persistence::core::errors::AuthorityRefusal;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Component, Path};
pub const SESSION_DIFF_BYTES: usize = 4 * 1024 * 1024;

pub fn session_history(
    c: &AuthorityConnection,
    p: &Value,
    db: &Connection,
    local: bool,
    project: impl FnOnce(Vec<Value>) -> ControlResult<Vec<Value>>,
) -> ControlResult {
    fields(p, &["session_id", "profile"])?;
    let sid = physical_target(db, c.session(p, "session:read")?, local)?;
    let rows =
        load_transcript(db, &sid).map_err(|_| AuthorityRefusal::new("storage_unavailable"))?;
    let messages = project(rows)?;
    Ok(json!({"count":messages.len(),"messages":messages}))
}
pub fn export_session(
    c: &AuthorityConnection,
    p: &Value,
    db: &Connection,
    local: bool,
    render: impl FnOnce(&str, &[Value], &str, bool) -> ControlResult<String>,
) -> ControlResult {
    fields(p, &["session_id", "profile", "format", "redact"])?;
    let sid = physical_target(db, c.session(p, "session:read")?, local)?;
    let fmt = match p.get("format").map(|v| v.as_str()).unwrap_or(Some("json")) {
        Some("json") => "json",
        Some("md" | "markdown") => "md",
        _ => return Err(invalid()),
    };
    let redact = p
        .get("redact")
        .map(|v| v.as_bool())
        .unwrap_or(Some(false))
        .ok_or_else(invalid)?;
    let rows =
        load_transcript(db, &sid).map_err(|_| AuthorityRefusal::new("storage_unavailable"))?;
    let content = render(&sid, &rows, fmt, redact)?;
    let safe: String = sid
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .take(96)
        .collect();
    Ok(
        json!({"filename":format!("amateras_conversation_{safe}.{fmt}"),"format":fmt,"content":content}),
    )
}
pub fn save_session(
    c: &AuthorityConnection,
    p: &Value,
    db: &Connection,
    local: bool,
    write_new: impl FnOnce(&str, &str) -> ControlResult<String>,
) -> ControlResult {
    fields(p, &["session_id", "profile"])?;
    let result = export_session(c, p, db, local, |sid, rows, _, _| {
        Ok(json!({"session_id":sid,"messages":rows}).to_string())
    })?;
    let file = write_new(
        result["filename"].as_str().ok_or_else(invalid)?,
        result["content"].as_str().ok_or_else(invalid)?,
    )?;
    Ok(json!({"file":file}))
}
pub fn pause_delegation(
    c: &AuthorityConnection,
    p: &Value,
    set: impl FnOnce(&str, bool) -> bool,
) -> ControlResult {
    fields(p, &["session_id", "profile", "paused"])?;
    c.authorize("session:control", p)?;
    if p.get("session_id").is_some_and(|s| s != "") {
        c.session(p, "session:control")?;
    }
    let paused = p
        .get("paused")
        .map(Value::as_bool)
        .unwrap_or(Some(true))
        .ok_or_else(invalid)?;
    Ok(json!({"paused":set(c.profile(),paused)}))
}
pub fn fit_frame(text: &str, budget: usize) -> &str {
    let mut used = 0usize;
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        used = used.saturating_add(json!(line).to_string().len().saturating_sub(2));
        if used > budget {
            return text[..end].strip_suffix('\n').unwrap_or(&text[..end]);
        }
        end += line.len();
    }
    text
}
pub fn rollback(
    c: &AuthorityConnection,
    p: &Value,
    kind: &str,
    idle: bool,
    authorized: impl FnOnce(&str, &str, &Value) -> bool,
    invoke: impl FnOnce(&str, &str, &Value) -> ControlResult,
) -> ControlResult {
    let keys: &[&str] = match kind {
        "list" => &["session_id", "profile", "undo_since", "undo_message_id"],
        "diff" => &["session_id", "profile", "hash"],
        "restore" => &["session_id", "profile", "hash", "file_path", "all"],
        "session_diff" => &["session_id", "profile"],
        _ => return Err(invalid()),
    };
    fields(p, keys)?;
    let sid = c.session(
        p,
        if kind == "restore" {
            "session:control"
        } else {
            "session:read"
        },
    )?;
    if matches!(kind, "restore" | "diff")
        && !p["hash"].as_str().is_some_and(|h| {
            !h.is_empty() && h.len() <= 64 && h.bytes().all(|b| b.is_ascii_hexdigit())
        })
    {
        return Err(invalid());
    }
    if (!p["all"].is_null() && !p["all"].is_boolean())
        || (!p["undo_since"].is_null() && !p["undo_since"].is_number())
        || (!p["undo_message_id"].is_null() && !p["undo_message_id"].is_i64())
    {
        return Err(invalid());
    }
    if kind == "restore" {
        let file = p
            .get("file_path")
            .map(Value::as_str)
            .unwrap_or(Some(""))
            .ok_or_else(invalid)?;
        if file.is_empty() && !idle {
            return Err(AuthorityRefusal::new("session_busy"));
        }
        if (!file.is_empty() && p["all"] == true)
            || file.contains('\0')
            || Path::new(file)
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(invalid());
        }
    }
    if !authorized(sid, kind, p) {
        return Err(denied());
    }
    let mut out = invoke(sid, kind, p)?;
    if let Some(diff) = out["diff"].as_str() {
        let fitted = fit_frame(diff, SESSION_DIFF_BYTES);
        if fitted.len() < diff.len() {
            let short = fitted.to_owned();
            out["diff"] = json!(short);
            out["truncated"] = json!(true);
        }
    }
    Ok(out)
}

crate::native::inputs::fields! {
    Params {
        all,
        file_path || "",
        format => "json",
        paused => true,
        profile,
        redact => false,
        undo_message_id,
        undo_since,
    }
}
