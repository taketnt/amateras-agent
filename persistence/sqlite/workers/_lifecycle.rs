//! Worker session verbs. Caller owns the receipt transaction.
use super::{
    _context,
    _receipt::{fields, invalid, now, refuse, WorkerResult},
};
use crate::persistence::workers::vocabulary::WORKER_CONSTRUCTOR_CONFIG_KEYS;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub const WORKER_LIFECYCLE_HANDLERS: &[&str] = &[
    "session.title",
    "session.title_source",
    "session.next_title",
    "session.activity",
    "session.activity_clear",
    "session.api_content",
    "session.message_api_content",
    "session.user_content",
    "session.create",
    "session.end",
    "session.lifecycle",
];
const IDENTITY: &[&str] = &[
    "user_id",
    "session_key",
    "chat_id",
    "chat_type",
    "thread_id",
    "parent_session_id",
    "cwd",
    "profile_name",
    "git_repo_root",
    "origin_json",
    "display_name",
];
pub fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}
fn numbered(title: &str) -> Option<(&str, u64)> {
    let (base, num) = title.rsplit_once(" #")?;
    Some((base, num.parse().ok()?))
}
fn next_title(db: &Connection, sid: &str, candidate: &str) -> WorkerResult<String> {
    let allowed:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND title=?2) OR EXISTS(SELECT 1 FROM worker_receipts r JOIN worker_executions w ON w.execution_id=r.execution_id WHERE w.session_id=?1 AND w.status='running' AND json_extract(r.result_json,'$.title_candidate')=?2)",params![sid,candidate],|r|r.get(0))?;
    if !allowed {
        return Err(refuse("permission_denied"));
    }
    let base = numbered(candidate).map_or(candidate, |p| p.0);
    let mut stmt =
        db.prepare("SELECT title FROM sessions WHERE title=? OR title LIKE ? ESCAPE '\\'")?;
    let mut high = 0;
    for title in stmt.query_map(params![base, format!("{} #%", escape_like(base))], |r| {
        r.get::<_, String>(0)
    })? {
        high = high.max(numbered(&title?).map_or(1, |(_, n)| n.max(1)));
    }
    Ok(if high == 0 {
        base.into()
    } else {
        format!("{base} #{}", high.checked_add(1).ok_or_else(invalid)?)
    })
}
fn optional_str(v: &Value) -> WorkerResult<Option<&str>> {
    if v.is_null() {
        Ok(None)
    } else {
        v.as_str().map(Some).ok_or_else(invalid)
    }
}
fn optional_time(v: &Value) -> WorkerResult<Option<f64>> {
    if v.is_null() {
        Ok(None)
    } else {
        v.as_f64()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(invalid)
    }
}
fn user_content(db: &Connection, sid: &str, name: &str, p: &Value) -> WorkerResult<usize> {
    let latest = name == "session.api_content";
    if latest {
        fields(p, &["content", "api_content"], &[])?
    } else if name == "session.message_api_content" {
        fields(p, &["row_id", "content", "api_content"], &[])?
    } else {
        fields(p, &["row_id", "content"], &["display_metadata"])?
    }
    let id = if latest {
        None
    } else {
        Some(
            p["row_id"]
                .as_i64()
                .filter(|&i| i > 0)
                .ok_or_else(invalid)?,
        )
    };
    let api = if name != "session.user_content" {
        Some(p["api_content"].as_str().ok_or_else(invalid)?)
    } else {
        None
    };
    let row=db.query_row("SELECT rowid,body FROM messages WHERE session_id=?1 AND (?2 IS NULL OR rowid=?2) AND json_extract(body,'$.role')='user' AND coalesce(json_extract(body,'$.active'),1)=1 ORDER BY seq DESC LIMIT 1",params![sid,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
    let Some((id, body)) = row else { return Ok(0) };
    let mut v: Value = serde_json::from_str(&body)?;
    if let Some(text) = api {
        if v["content"] != p["content"] {
            return Ok(0);
        }
        v["api_content"] = json!(text);
    } else {
        v["content"] = p["content"].clone();
        if let Some(metadata) = p.get("display_metadata") {
            let obj = metadata.as_object().ok_or_else(invalid)?;
            v.as_object_mut().ok_or_else(invalid)?.remove("api_content");
            if !v["display_metadata"].is_object() {
                v["display_metadata"] = json!({});
            }
            for (k, value) in obj {
                v["display_metadata"][k] = value.clone();
            }
        }
    }
    Ok(db.execute(
        "UPDATE messages SET body=? WHERE session_id=? AND rowid=?",
        params![v.to_string(), sid, id],
    )?)
}
pub fn handle(db: &Connection, sid: &str, op: &str, p: &Value) -> WorkerResult<Value> {
    let value = match op {
        "session.create" => {
            let mut optional = IDENTITY.to_vec();
            optional.extend(["model", "model_config", "system_prompt"]);
            fields(p, &["source"], &optional)?;
            let current = _context::worker_context(db, sid)?;
            if p["source"] != current["source"]
                || IDENTITY
                    .iter()
                    .any(|&k| !p[k].is_null() && p[k] != current[k])
            {
                return Err(refuse("permission_denied"));
            }
            for (key, v) in p.as_object().ok_or_else(invalid)? {
                if key != "model_config" {
                    optional_str(v)?;
                }
            }
            let config = &p["model_config"];
            if !config.is_null() {
                fields(config, &[], WORKER_CONSTRUCTOR_CONFIG_KEYS)?;
            }
            let raw = config
                .as_object()
                .filter(|o| !o.is_empty())
                .map(|_| config.to_string());
            db.execute("UPDATE sessions SET model=coalesce(model,?1),model_config=CASE WHEN model_config IS NULL THEN ?2 WHEN ?2 IS NOT NULL AND json_type(model_config,'$._delegate_from') IS NOT NULL THEN json_patch(model_config,?2) ELSE model_config END WHERE id=?3",params![p["model"].as_str(),raw,sid])?;
            if current["system_prompt_hash"].is_null() && p["system_prompt"].is_string() {
                _context::handle(
                    db,
                    sid,
                    "session.prompt",
                    &json!({"system_prompt":p["system_prompt"]}),
                )?;
            }
            json!(sid)
        }
        "session.end" => {
            fields(p, &["end_reason"], &[])?;
            let reason = p["end_reason"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?;
            db.execute("UPDATE sessions SET ended_at=?,end_reason=?,turn_started_at=NULL WHERE id=? AND ended_at IS NULL",params![now(),reason,sid])?;
            Value::Null
        }
        "session.lifecycle" => {
            fields(p, &[], &[])?;
            let last = db
                .query_row(
                    "SELECT body FROM messages WHERE session_id=? ORDER BY seq DESC LIMIT 1",
                    [sid],
                    |r| r.get::<_, String>(0),
                )
                .optional()?;
            if let Some(raw) = last {
                let msg: Value = serde_json::from_str(&raw)?;
                let finish = msg["finish_reason"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                let role = msg["role"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                json!(
                    if matches!(finish.as_str(), "error" | "agent_error" | "content_filter") {
                        "error"
                    } else if finish == "interrupted"
                        || matches!(role.as_str(), "tool" | "user")
                        || role == "assistant" && !msg["tool_calls"].is_null()
                    {
                        "interrupted"
                    } else {
                        "complete"
                    }
                )
            } else {
                json!("empty")
            }
        }
        "session.title" | "session.title_source" => {
            let source = p["source"]
                .as_str()
                .filter(|s| matches!(*s, "user" | "derived" | "llm"))
                .ok_or_else(invalid)?;
            if op == "session.title_source" {
                fields(p, &["source"], &[])?;
                json!(
                    db.execute(
                        "UPDATE sessions SET title_source=? WHERE id=? AND title IS NOT NULL",
                        params![source, sid]
                    )? > 0
                )
            } else {
                fields(p, &["source", "title"], &[])?;
                let title = optional_str(&p["title"])?
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let conflict: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE title=? AND id!=?)",
                    params![title, sid],
                    |r| r.get(0),
                )?;
                if conflict || title.is_some_and(|s| s.chars().count() > 256 || s.contains('\0')) {
                    return Ok(
                        json!({"value":false,"error":"Title unavailable or invalid","title_candidate":p["title"]}),
                    );
                }
                json!(
                    db.execute(
                        "UPDATE sessions SET title=?,title_source=? WHERE id=?",
                        params![title, title.map(|_| source), sid]
                    )? > 0
                )
            }
        }
        "session.next_title" => {
            fields(p, &["base_title"], &[])?;
            json!(next_title(
                db,
                sid,
                p["base_title"].as_str().ok_or_else(invalid)?
            )?)
        }
        "session.activity" => {
            fields(
                p,
                &["ts", "description", "provenance"],
                &["turn_started_at"],
            )?;
            let ts = optional_time(&p["ts"])?.unwrap_or_else(now);
            let started = optional_time(&p["turn_started_at"])?;
            let desc = optional_str(&p["description"])?
                .unwrap_or_default()
                .chars()
                .take(256)
                .collect::<String>();
            let provenance = optional_str(&p["provenance"])?.unwrap_or("unknown");
            db.execute("UPDATE sessions SET last_activity_at=?1,last_activity_description=?2,last_activity_provenance=?3,turn_started_at=CASE WHEN ended_at IS NULL THEN COALESCE(CASE WHEN ?4 IS NOT NULL THEN (SELECT min(started_at) FROM session_admissions WHERE status='started' AND target_session_id=?5) END,?4,turn_started_at) END WHERE id=?5 AND (last_activity_at IS NULL OR last_activity_at<?1)",params![ts,desc,provenance,started,sid])?;
            Value::Null
        }
        "session.activity_clear" => {
            fields(p, &[], &[])?;
            db.execute("UPDATE sessions SET last_activity_description='',last_activity_provenance='unknown',turn_started_at=CASE WHEN ended_at IS NULL THEN (SELECT min(started_at) FROM session_admissions WHERE status='started' AND target_session_id=?1) END WHERE id=?1",[sid])?;
            Value::Null
        }
        "session.api_content" | "session.message_api_content" | "session.user_content" => {
            json!(user_content(db, sid, op, p)?)
        }
        _ => return Err(invalid()),
    };
    Ok(json!({"value":value}))
}

crate::native::inputs::fields! {
    Payload {
        model_config,
        row_id,
        turn_started_at,
    }
}

crate::native::inputs::required! {
    Payload {
        api_content,
        base_title,
        content,
        description,
        display_metadata,
        end_reason,
        provenance,
        source,
        title,
        ts,
    }
    Row {
        finish_reason,
        has_tool_calls,
        role,
        source,
        title,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        display_metadata ["display_metadata"],
        source ["source"],
    }
}
