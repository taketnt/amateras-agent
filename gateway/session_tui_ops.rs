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

use super::{
    session_stored_reads::{ReadBinding, TranscriptHost},
    session_transcript_rows::display_row,
    session_usage::{inspection_stats, UsageReading},
    session_worktrees::inspected_worktrees,
};
use crate::{
    hermes_cli::{
        session_export::{
            default_save_filename, export_timings, normalize_save_format, render_session_for_save,
        },
        session_export_html::generate_html_export,
        session_export_md::redact_session_data,
    },
    persistence::sqlite::conversation::_store::{
        messages::display_read_fits,
        model_config::compression_tip_on,
        sessions::get_session,
        sql_common::{in_one_read, resume_lineage_ids},
        stored_reads::display_generations,
    },
    tui_gateway::contracts::registry::v1,
};

pub fn inspection_method(method: &str) -> bool {
    matches!(
        method,
        "session.stats" | "session.account_usage" | "session.export" | "session.worktrees"
    )
}

/// The binding's generation covers all public readings and allowed roots.
/// Providers are never contacted by these handlers.
pub trait InspectionHost: TranscriptHost {
    fn usage(&self, _: &ReadBinding) -> ControlResult<UsageReading> {
        Ok(UsageReading::default())
    }
    fn account_lines(&self, _: &ReadBinding) -> ControlResult<Vec<String>> {
        Ok(vec![])
    }
    fn checkout_roots(&self, _: &ReadBinding) -> Vec<std::path::PathBuf> {
        vec![]
    }
    fn allow_export(&self, _: &ReadBinding, _redact: bool) -> bool {
        false
    }
    fn redact(&self, _: &ReadBinding, _text: &str) -> Option<String> {
        None
    }
}

fn storage<E>(_: E) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn too_large() -> AuthorityRefusal {
    AuthorityRefusal::new("export_too_large")
}

fn render_export(
    db: &Connection,
    owner: &impl InspectionHost,
    b: &ReadBinding,
    p: &Value,
    row: &Value,
) -> ControlResult {
    let format =
        normalize_save_format(p["format"].as_str().unwrap_or("json")).map_err(|_| invalid())?;
    let redact = p["redact"] == true;
    if !owner.allow_export(b, redact) {
        return Err(denied());
    }
    let ids = resume_lineage_ids(db, &b.target).map_err(storage)?;
    if ids.iter().any(|id| !owner.readable(db, b, id)) {
        return Err(denied());
    }
    if !display_read_fits(db, &ids, 16384, 32 * 1024 * 1024).map_err(storage)? {
        return Err(too_large());
    }
    let mut messages = Vec::new();
    for (raw, _) in display_generations(db, &ids).map_err(storage)? {
        let id = raw["_row_id"].clone();
        let Some(mut msg) = display_row(raw, false) else {
            continue;
        };
        if msg["role"] == "system" {
            continue;
        }
        msg["content"] = msg["text"].take();
        msg.as_object_mut().expect("display row").remove("text");
        msg["id"] = id;
        messages.push(msg);
    }
    let mut snapshot = json!({"id":b.target,"messages":messages,"message_count":messages.len(),"timings":export_timings(&messages)});
    for key in ["title", "source", "model"] {
        if let Some(s) = row[key].as_str() {
            snapshot[key] = json!(s);
        }
    }
    for key in ["started_at", "ended_at"] {
        if row[key].is_number() {
            snapshot[key] = row[key].clone();
        }
    }
    if redact {
        snapshot = redact_session_data(&snapshot, &|s| owner.redact(b, s))
            .map_err(|_| AuthorityRefusal::new("redaction_failed"))?;
    }
    let content =
        render_session_for_save(&snapshot, format, |value| Ok(generate_html_export(value)))
            .map_err(storage)?;
    if content.len() > SESSION_DIFF_BYTES {
        return Err(too_large());
    }
    let id = snapshot["id"].as_str().unwrap_or("session");
    let filename =
        default_save_filename(&id.chars().take(48).collect::<String>(), format).map_err(storage)?;
    let reply = json!({"filename":filename,"content":content,"format":format});
    if reply.to_string().len() > crate::tui_gateway::transport::MAX_FRAME - 4096 {
        return Err(too_large());
    }
    Ok(reply)
}

fn inspect_snapshot(
    db: &Connection,
    owner: &impl InspectionHost,
    b: &ReadBinding,
    m: &str,
    p: &Value,
) -> ControlResult {
    if !owner.readable(db, b, &b.target) {
        return Err(denied());
    }
    if m == "session.worktrees" {
        let tip = compression_tip_on(db, &b.target).map_err(storage)?;
        if !owner.readable(db, b, &tip) {
            return Err(denied());
        }
        return inspected_worktrees(db, &tip, &owner.checkout_roots(b));
    }
    let row = get_session(db, &b.target)
        .map_err(storage)?
        .ok_or_else(|| AuthorityRefusal::new("not_found"))?;
    match m {
        "session.export" => render_export(db, owner, b, p, &row),
        "session.stats" => Ok(inspection_stats(&row, &owner.usage(b)?)),
        "session.account_usage" => {
            let lines = owner.account_lines(b)?;
            if lines.len() > 128
                || lines
                    .iter()
                    .any(|s| s.len() > 4096 || s.chars().any(char::is_control))
            {
                return Err(AuthorityRefusal::new("invalid_result"));
            }
            Ok(json!({"lines":lines}))
        }
        _ => Err(invalid()),
    }
}

/// Stored worktrees can be inspected before a viewer subscribes. The other
/// reads retain the subscription requirement of the session dispatcher.
pub fn inspect_session(
    db: &Connection,
    owner: &impl InspectionHost,
    a: &AuthorityConnection,
    m: &str,
    p: &Value,
) -> ControlResult {
    if !inspection_method(m) {
        return Err(invalid());
    }
    let spec = v1(m).ok_or_else(invalid)?;
    spec.check_input(p).map_err(|_| invalid())?;
    a.authorize("session:read", p)?;
    let sid = if m == "session.worktrees" {
        super::session_controls::text(&p["session_id"])?
    } else {
        a.session(p, "session:read")?
    };
    if m == "session.export" {
        normalize_save_format(p["format"].as_str().unwrap_or("json")).map_err(|_| invalid())?;
    }
    let b = owner.resolve_read(a, sid, None)?;
    if b.logical != sid
        || b.subject != a.subject()
        || b.profile != a.profile()
        || b.target.trim().is_empty()
    {
        return Err(denied());
    }
    let result =
        in_one_read(db, |db| Ok(inspect_snapshot(db, owner, &b, m, p))).map_err(storage)??;
    if owner.resolve_read(a, sid, None)? != b {
        return Err(denied());
    }
    spec.check_output(&result)
        .map_err(|_| AuthorityRefusal::new("invalid_result"))?;
    Ok(result)
}
