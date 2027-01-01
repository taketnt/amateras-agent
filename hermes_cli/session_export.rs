//! Shared session projections and renderers. These functions do not start a turn.
use crate::{
    cron::jobs_time::utc_iso,
    persistence::{
        core::identity::SessionId,
        housekeeping::maintenance::{
            ExportedMessage, SessionExport, SessionLineageExport, SessionMaintenance,
        },
    },
    storage_limits::resolved_max_export_messages,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, &'static str>;
pub const SAVE_FORMATS: [&str; 3] = ["json", "md", "html"];
pub const SAVE_USAGE: &str =
    "/save <json|md|html> [filename] [redact]\nDefault location: ~/.amateras/sessions/saved/";

pub fn normalize_export_format(fmt: &str) -> Result<&'static str> {
    match fmt.trim().to_ascii_lowercase().as_str() {
        "" if fmt.is_empty() => Ok("jsonl"),
        "jsonl" => Ok("jsonl"),
        "md" | "markdown" => Ok("markdown"),
        _ => Err("unsupported export format"),
    }
}

pub fn normalize_export_only(only: Option<&str>) -> Result<Option<&'static str>> {
    let Some(filter) = only else {
        return Ok(None);
    };
    match filter.trim().to_ascii_lowercase().as_str() {
        "user" | "prompts" | "user-prompts" | "user_prompts" => Ok(Some("user-prompts")),
        _ => Err("unsupported export filter"),
    }
}

pub fn normalize_save_format(fmt: &str) -> Result<&'static str> {
    match fmt.trim().to_ascii_lowercase().as_str() {
        "" if fmt.is_empty() => Ok("json"),
        "json" | "snapshot" => Ok("json"),
        "md" | "markdown" => Ok("md"),
        "html" => Ok("html"),
        _ => Err("expected json, md or html"),
    }
}

pub(super) fn epoch(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|t| (0.0..=4_200_000_000.0).contains(t))
}

pub(super) fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        _ => value.to_string(),
    }
}

pub(super) fn first(row: &Value, keys: &[&str], fallback: &str) -> String {
    keys.iter()
        .map(|key| plain(&row[*key]))
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.into())
}

pub(super) fn iso(value: &Value, seconds: bool) -> String {
    if let Some(time) = epoch(value) {
        let stamp = utc_iso(time);
        if seconds {
            return format!("{}Z", &stamp[..19]);
        }
        return stamp.replace("+00:00", "Z");
    }
    plain(value)
}

fn messages(session: &Value) -> impl Iterator<Item = &Value> {
    session["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row.is_object())
}

fn message_text(content: &Value) -> String {
    fn part(item: &Value) -> String {
        for key in ["text", "content"] {
            if let Some(text) = item[key].as_str() {
                return text.to_string();
            }
        }
        plain(item)
    }
    match content.as_array() {
        Some(parts) => parts
            .iter()
            .map(part)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        None => part(content),
    }
}

pub fn iter_user_prompt_records(sessions: &[Value]) -> impl Iterator<Item = Value> + '_ {
    sessions.iter().flat_map(|session| {
        let id = first(session, &["id", "session_id"], "");
        messages(session)
            .filter(|m| m["role"] == "user")
            .enumerate()
            .map(move |(i, m)| {
                let mut record = json!({
                    "session_id": id, "index": i+1, "role": "user",
                    "created_at": (!m["timestamp"].is_null()).then(|| iso(&m["timestamp"], true)),
                    "text": message_text(&m["content"])
                });
                if !m["id"].is_null() {
                    record["message_id"] = m["id"].clone();
                }
                for key in ["platform_message_id", "event_id"] {
                    if !plain(&m[key]).is_empty() {
                        record["event_id"] = m[key].clone();
                        break;
                    }
                }
                record
            })
    })
}

pub fn export_record_count(
    sessions: &[Value],
    only: Option<&str>,
) -> Result<(usize, &'static str)> {
    Ok(if normalize_export_only(only)?.is_some() {
        (iter_user_prompt_records(sessions).count(), "prompt")
    } else {
        (sessions.len(), "session")
    })
}

pub(super) fn heading(text: &str) -> String {
    text.replace(['\r', '\n'], " ").trim().to_string()
}

pub(super) fn fenced(text: &str, language: &str) -> String {
    let longest = text
        .split(|c| c != char::from(96))
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "\u{60}".repeat(3.max(longest + 1));
    format!("{fence}{language}\n{text}\n{fence}")
}

fn append_messages(lines: &mut Vec<String>, session: &Value, marker: &str) {
    let start = lines.len();
    for m in messages(session).filter(|m| m["role"] != "system") {
        let stamp = iso(&m["timestamp"], true);
        let suffix = if stamp.is_empty() {
            String::new()
        } else {
            format!(" - {}", heading(&stamp))
        };
        let body = message_text(&m["content"]);
        if m["role"] == "tool" {
            let tool = first(m, &["tool_name", "name"], "tool");
            let escaped = tool
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&#x27;");
            lines.push(format!(
                "{marker} Tool: {}{suffix}\n\n<details><summary>{escaped}</summary>\n\n{}\n\n</details>\n",
                heading(&tool),
                fenced(&body, "text")
            ));
        } else {
            let role = heading(&first(m, &["role"], "unknown"));
            let mut label = role.to_lowercase();
            if let Some(head) = label.get_mut(..1) {
                head.make_ascii_uppercase();
            }
            lines.push(format!("{marker} {label}{suffix}\n\n{body}\n"));
        }
    }
    if lines.len() == start {
        lines.push("_No messages found._\n".into());
    }
}

pub fn render_sessions_export(sessions: &[Value], fmt: &str, only: Option<&str>) -> Result<String> {
    let prompts = normalize_export_only(only)?.is_some();
    if normalize_export_format(fmt)? == "jsonl" {
        let mut out = String::new();
        let mut append = |row: &Value| {
            out.push_str(&row.to_string());
            out.push('\n');
        };
        if prompts {
            for row in iter_user_prompt_records(sessions) {
                append(&row);
            }
        } else {
            sessions.iter().for_each(append);
        }
        return Ok(out);
    }
    let mut lines = Vec::new();
    let single = sessions.len() == 1;
    if !single {
        lines.push(if prompts {
            "# User prompts export\n".into()
        } else {
            "# Amateras sessions export\n".into()
        });
    }
    for s in sessions {
        let id = heading(&first(s, &["id", "session_id"], "unknown"));
        let title = heading(&plain(&s["title"]));
        let marker = if single { "#" } else { "##" };
        let body = if single { "##" } else { "###" };
        lines.push(if prompts && single {
            format!("# User prompts for session {id}")
        } else if prompts {
            format!("## Session {id}")
        } else {
            let name = if title.is_empty() { &id } else { &title };
            format!("{marker} Session: {name}")
        });
        lines.push(format!("- Session ID: `{id}`"));
        for (key, label) in [("source", "Source"), ("model", "Model")] {
            let value = heading(&plain(&s[key]));
            if !value.is_empty() {
                lines.push(format!("- {label}: `{value}`"));
            }
        }
        if !title.is_empty() {
            lines.push(format!("- Title: {title}"));
        }
        let started = iso(&s["started_at"], true);
        if !started.is_empty() {
            lines.push(format!("- Started: {}", heading(&started)));
        }
        if !s["message_count"].is_null() {
            lines.push(format!("- Messages: {}", plain(&s["message_count"])));
        }
        lines.push(String::new());
        if prompts {
            let mut found = false;
            for p in iter_user_prompt_records(std::slice::from_ref(s)) {
                found = true;
                let stamp = first(&p, &["created_at"], "timestamp unavailable");
                lines.push(format!("{body} {}. {}", p["index"], heading(&stamp)));
                if !p["message_id"].is_null() {
                    lines.push(format!("Message ID: `{}`\n", plain(&p["message_id"])));
                }
                lines.push(format!("{}\n", plain(&p["text"])));
            }
            if !found {
                lines.push("_No user prompts found._\n".into());
            }
        } else {
            append_messages(&mut lines, s, body);
        }
    }
    if prompts && sessions.is_empty() {
        lines.push("_No user prompts found._".into());
    }
    Ok(format!("{}\n", lines.join("\n").trim_end_matches('\n')))
}

pub fn export_projection(transcript: bool) -> Value {
    if transcript {
        json!({"include_compacted":true})
    } else {
        json!({"include_inactive":true})
    }
}

pub fn export_timings(rows: &[Value]) -> Value {
    let mut counts = BTreeMap::<String, usize>::new();
    let mut tool_calls = 0;
    let mut timed = Vec::new();
    for row in rows {
        *counts.entry(first(row, &["role"], "unknown")).or_default() += 1;
        tool_calls += match &row["tool_calls"] {
            Value::Array(items) => items.len(),
            Value::Null | Value::Bool(false) => 0,
            Value::Object(o) if o.is_empty() => 0,
            Value::String(s) if s.is_empty() => 0,
            _ => 1,
        };
        if let Some(t) = epoch(&row["timestamp"]) {
            timed.push((row, t));
        }
    }
    let gap = |a: f64, b: f64| ((b - a) * 1000.0).round_ties_even().max(0.0) as u64;
    let mut intervals = Vec::new();
    let mut largest = None;
    for pair in timed.windows(2) {
        let (a, t) = pair[0];
        let (b, u) = pair[1];
        let ms = gap(t, u);
        largest = largest.max(Some(ms));
        intervals.push(json!({
            "from_message_id":a["id"], "to_message_id":b["id"],
            "from_role":a["role"], "to_role":b["role"], "gap_ms":ms
        }));
    }
    let start = timed.first().map(|item| item.1);
    let end = timed.last().map(|item| item.1);
    json!({
        "source":"message_timestamps", "available":!timed.is_empty(), "complete":false,
        "unavailable_reason":timed.is_empty().then_some("no_timestamped_messages"),
        "message_timestamps":{"available":timed.len(), "missing":rows.len()-timed.len()},
        "first_message_at":start.map(utc_iso), "last_message_at":end.map(utc_iso),
        "wall_clock_ms":start.zip(end).map(|(a,b)|gap(a,b)), "largest_gap_ms":largest,
        "role_counts":counts, "tool_result_count":counts.get("tool").copied().unwrap_or_default(),
        "tool_calls_emitted":tool_calls, "intervals":intervals
    })
}

fn with_rows(mut value: Value, rows: &[ExportedMessage]) -> Value {
    let messages: Vec<_> = rows.iter().map(|r| r.as_wire_row()).collect();
    value["timings"] = export_timings(&messages);
    value["messages"] = Value::Array(messages);
    value
}

pub fn to_legacy_export_dict(export: &SessionExport) -> Value {
    with_rows(Value::Object(export.session.as_dict()), &export.messages)
}

pub fn lineage_export_dict(export: &SessionLineageExport) -> Result<Value> {
    let segments: Vec<_> = export.segments.iter().map(to_legacy_export_dict).collect();
    let mut tip = segments.last().cloned().ok_or("empty session lineage")?;
    tip["segments"] = Value::Array(segments);
    let ids: Vec<_> = export.lineage_session_ids.iter().map(|id| &id.0).collect();
    tip["lineage_session_ids"] = json!(ids);
    tip["message_count"] = json!(export.message_count);
    Ok(with_rows(tip, &export.messages))
}

pub fn assert_exports_safe(
    store: &impl SessionMaintenance,
    ids: &[SessionId],
    limit: i64,
) -> Result<()> {
    if limit != 0 {
        for id in ids {
            store
                .assert_export_safe(
                    id,
                    u64::try_from(limit).map_err(|_| "negative export limit")?,
                )
                .map_err(|_| "session size check failed")?;
        }
    }
    Ok(())
}

pub fn drop_undone_rows(export: &mut Value) -> Result<()> {
    let keep = |flag: &Value| flag == true || flag.as_i64() == Some(1);
    let rows = export["messages"]
        .as_array_mut()
        .ok_or("missing messages")?;
    rows.retain(|row| keep(&row["active"]) || keep(&row["compacted"]));
    let timings = export_timings(rows);
    export["timings"] = timings;
    Ok(())
}

pub fn load_save_snapshot(
    store: &impl SessionMaintenance,
    id: &SessionId,
    fmt: &str,
    config: &Value,
) -> Result<Option<Value>> {
    let transcript = normalize_save_format(fmt)? != "json";
    if !transcript {
        let limit = resolved_max_export_messages(config);
        assert_exports_safe(
            store,
            std::slice::from_ref(id),
            i64::try_from(limit).map_err(|_| "export limit out of range")?,
        )?;
    }
    let Some(record) = store
        .export_session(id, transcript, !transcript)
        .map_err(|_| "cannot load session")?
    else {
        return Ok(None);
    };
    let mut value = to_legacy_export_dict(&record);
    if !transcript {
        drop_undone_rows(&mut value)?;
    }
    Ok(Some(value))
}

pub fn render_session_for_save(
    session: &Value,
    fmt: &str,
    html: impl FnOnce(&Value) -> Result<String>,
) -> Result<String> {
    match normalize_save_format(fmt)? {
        "json" => serde_json::to_string_pretty(session).map_err(|_| "invalid export"),
        "md" => render_sessions_export(std::slice::from_ref(session), "md", None),
        _ => html(session),
    }
}

pub fn default_save_filename(id: &str, fmt: &str) -> Result<String> {
    let safe: String = id
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(*c, '-' | '_'))
        .collect();
    let key = if safe.is_empty() { "session" } else { &safe };
    Ok(format!(
        "amateras_session_{key}.{}",
        normalize_save_format(fmt)?
    ))
}

crate::native::inputs::fields! {
    Message {
        content,
        event_id,
        id,
        name || "tool",
        platform_message_id,
        timestamp,
        tool_name,
    }
    Msg {
        role || "unknown",
        timestamp,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Session {
        id,
        message_count,
        messages,
        started_at,
    }
}

crate::native::inputs::required! {
    Export {
        messages,
    }
    Prompt {
        index_field ["index"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Message {
        platform_message_id_or_event_id ["platform_message_id", "event_id"],
        tool_name_or_name ["tool_name", "name"],
    }
    Session {
        id_or_session_id ["id", "session_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Export {
        id,
    }
    Prompt {
        created_at || "timestamp unavailable",
        message_id,
        text || "",
    }
}

crate::native::inputs::assign! {
    Export {
        set_messages ["messages"],
        set_timings ["timings"],
    }
    Record {
        set_event_id ["event_id"],
        set_message_id ["message_id"],
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_not_system ["role"] ne => "system",
    }
}

crate::native::inputs::normalized! {
    Session {
        title_strip ["title"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_projection_ignores_deleted_rows_and_never_copies_text() {
        let mut export = json!({"messages":[
            {"active":1,"id":1,"role":"user","timestamp":9,"content":"private"},
            {"active":0,"compacted":0,"id":2,"timestamp":12},
            {"active":false,"compacted":true,"id":3,"role":"tool","timestamp":"broken"},
            {"active":1,"id":4,"timestamp":"10.125","tool_calls":[{"args":"private"}]}
        ]});
        drop_undone_rows(&mut export).unwrap();
        let timing = &export["timings"];
        assert!(!timing.to_string().contains("private"));
        assert_eq!(timing["message_timestamps"]["missing"], 1);
        assert_eq!(timing["intervals"][0]["to_message_id"], 4);
        assert_eq!(timing["largest_gap_ms"], 1125);
        assert_eq!(timing["tool_calls_emitted"], 1);
        assert_eq!(timing["tool_result_count"], 1);
        assert_eq!(export["messages"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn filters_and_tool_fences() {
        let sessions = [json!({"id":"s","messages":[
            {"role":"system","content":"hidden"},
            {"role":"user","content":[{"text":"日本語"},{"content":"text"}],"timestamp":0},
            {"role":"tool","name":"<name>","content":"```"}
        ]})];
        let prompts = render_sessions_export(&sessions, "jsonl", Some("prompts")).unwrap();
        let row: Value = serde_json::from_str(&prompts).unwrap();
        assert_eq!(row["created_at"], "1970-01-01T00:00:00Z");
        assert_eq!(row["text"], "日本語\ntext");
        assert_eq!(export_record_count(&sessions, Some("user")).unwrap().0, 1);
        let md = render_sessions_export(&sessions, "md", None).unwrap();
        assert!(!md.contains("hidden"));
        assert!(md.contains("&lt;name&gt;"));
        assert!(md.contains("````text"));
        assert!(default_save_filename("id", "../bad").is_err());
        assert!(normalize_export_only(Some("bad")).is_err());
    }
}
