use super::{
    core::{CANONICAL_BOT_CHAT_TITLE, MAX_TITLE_LENGTH},
    model_config::compression_tip_on,
    sessions::get_session,
    sql_common::{escape_like, resume_lineage_ids, RECOVERABLE_END_REASONS},
};
use rusqlite::{params, Connection, OptionalExtension, Result, TransactionBehavior};
use serde_json::Value;

pub fn bot_chat_title_released(archived: bool, auto_archived: bool, reason: Option<&str>) -> bool {
    archived && !auto_archived && !RECOVERABLE_END_REASONS.contains(&reason.unwrap_or_default())
}
pub fn sanitize_title(input: Option<&str>) -> Result<Option<String>> {
    let clean:String=input.unwrap_or_default().chars().filter(|&c|!matches!(c as u32,
        0..=8|11|12|14..=31|127|0x200b..=0x200f|0x2028..=0x202e|0x2060..=0x2069|0xfeff|0xfff9..=0xfffc)).collect();
    let title = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.chars().count() > MAX_TITLE_LENGTH {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok((!title.is_empty()).then_some(title))
}
fn rank(source: Option<&str>) -> u8 {
    match source {
        Some("user") | None => 2,
        Some("llm") => 1,
        _ => 0,
    }
}
fn released(db: &Connection, sid: &str, archived: i64) -> Result<bool> {
    let tip = compression_tip_on(db, sid)?;
    let reason: Option<String> =
        db.query_row("SELECT end_reason FROM sessions WHERE id=?", [tip], |r| {
            r.get(0)
        })?;
    Ok(bot_chat_title_released(
        archived != 0,
        archived == 2,
        reason.as_deref(),
    ))
}
fn set(db: &mut Connection, sid: &str, input: Option<&str>, source: &str) -> Result<bool> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let changed = set_in_transaction(&tx, sid, input, source)?;
    tx.commit()?;
    Ok(changed)
}
pub(crate) fn set_in_transaction(
    tx: &rusqlite::Transaction<'_>,
    sid: &str,
    input: Option<&str>,
    source: &str,
) -> Result<bool> {
    let title = sanitize_title(input)?;
    let current: Option<(Option<String>, Option<String>, bool)> = tx
        .query_row(
            "SELECT title,title_source,hidden FROM sessions WHERE id=?",
            [sid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((old, origin, hidden)) = current else {
        return Ok(false);
    };
    if hidden && old.as_deref() == Some(CANONICAL_BOT_CHAT_TITLE) && title != old {
        return if source == "user" {
            Err(rusqlite::Error::InvalidQuery)
        } else {
            Ok(false)
        };
    }
    if source != "user"
        && old.is_some()
        && rank(origin.as_deref()) >= rank(Some(source))
        && !(title.is_some() && source == "derived" && origin.as_deref() == Some("derived"))
    {
        return Ok(false);
    }
    if let Some(t) = title.as_deref() {
        let conflict:Option<(String,i64,bool)>=tx.query_row("SELECT id,archived,
            (row_count=0 AND ended_at IS NOT NULL AND archived=0 AND hidden=0 AND model_config IS NULL AND
            NOT EXISTS(SELECT 1 FROM messages WHERE session_id=sessions.id))
            FROM sessions WHERE title=? AND id!=? LIMIT 1",params![t,sid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        if let Some((other, archived, ghost)) = conflict {
            if !(resume_lineage_ids(tx, sid)?.contains(&other)
                || ghost
                || t == CANONICAL_BOT_CHAT_TITLE && released(tx, &other, archived)?)
            {
                return Err(rusqlite::Error::InvalidParameterName(
                    "session title already in use".into(),
                ));
            }
            tx.execute(
                "UPDATE sessions SET title=NULL,title_source=NULL WHERE id=? AND title=?",
                params![other, t],
            )?;
        }
    }
    let changed=tx.execute("UPDATE sessions SET title=?,title_source=? WHERE id=? AND title IS ? AND title_source IS ?",
        params![title,title.as_ref().map(|_|source),sid,old,origin])?;
    if changed != 1 {
        return Ok(false);
    }
    Ok(true)
}
pub fn set_session_title(db: &mut Connection, sid: &str, title: Option<&str>) -> Result<bool> {
    set(db, sid, title, "user")
}
pub fn set_auto_title(db: &mut Connection, sid: &str, title: &str, source: &str) -> Result<bool> {
    if !matches!(source, "llm" | "derived") {
        return Err(rusqlite::Error::InvalidQuery);
    }
    set(db, sid, Some(title), source)
}
pub fn get_session_title(db: &Connection, sid: &str) -> Result<Option<String>> {
    Ok(db
        .query_row("SELECT title FROM sessions WHERE id=?", [sid], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()?
        .flatten())
}
pub fn get_session_title_source(db: &Connection, sid: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT title_source FROM sessions WHERE id=? AND title IS NOT NULL",
            [sid],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}
pub fn set_session_title_source(db: &Connection, sid: &str, source: &str) -> Result<bool> {
    if !matches!(source, "llm" | "derived" | "user") {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(db.execute(
        "UPDATE sessions SET title_source=? WHERE id=? AND title IS NOT NULL",
        [source, sid],
    )? > 0)
}
pub fn get_session_by_title(db: &Connection, title: &str) -> Result<Option<Value>> {
    let row: Option<(String, i64)> = db
        .query_row(
            "SELECT id,archived FROM sessions WHERE title=?",
            [title],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((sid, archived)) = row else {
        return Ok(None);
    };
    if title == CANONICAL_BOT_CHAT_TITLE && archived != 0 && released(db, &sid, archived)? {
        return Ok(None);
    }
    get_session(db, &sid)
}
pub fn resolve_session_by_title(db: &Connection, title: &str) -> Result<Option<String>> {
    if title != CANONICAL_BOT_CHAT_TITLE {
        let row:Option<String>=db.query_row("SELECT id FROM sessions WHERE title LIKE ? ESCAPE '\\' ORDER BY started_at DESC LIMIT 1",
            [format!("{} #%",escape_like(title))],|r|r.get(0)).optional()?;
        if row.is_some() {
            return Ok(row);
        }
    }
    Ok(get_session_by_title(db, title)?.and_then(|v| v["id"].as_str().map(str::to_owned)))
}
fn numbered(title: &str) -> Option<(&str, u64)> {
    let (base, suffix) = title.rsplit_once(" #")?;
    Some((base, suffix.parse().ok()?))
}
pub fn get_next_title_in_lineage(db: &Connection, title: &str) -> Result<String> {
    let base = numbered(title).map_or(title, |v| v.0);
    let mut stmt =
        db.prepare("SELECT title FROM sessions WHERE title=? OR title LIKE ? ESCAPE '\\'")?;
    let mut rows = stmt.query(params![base, format!("{} #%", escape_like(base))])?;
    let mut max = 0u64;
    while let Some(row) = rows.next()? {
        max = max.max(numbered(&row.get::<_, String>(0)?).map_or(1, |v| v.1.max(1)));
    }
    Ok(if max == 0 {
        base.into()
    } else {
        format!(
            "{base} #{}",
            max.checked_add(1).ok_or(rusqlite::Error::InvalidQuery)?
        )
    })
}

crate::native::patterns::compiled!(TITLE_CONTROL_PATTERN, r#"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]"#);

crate::native::patterns::compiled!(
    TITLE_INVISIBLE_PATTERN,
    r#"[\x{200b}-\x{200f}\x{2028}-\x{202e}\x{2060}-\x{2069}\x{feff}\x{fffc}\x{fff9}-\x{fffb}]"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Session {
        archived,
        auto_archived,
    }
}

crate::native::inputs::required! {
    Conflict {
        archived,
        auto_archived,
        ghost,
        hidden,
        id,
    }
    Current {
        hidden,
        title,
        title_source,
    }
    Exact {
        id,
    }
    Row {
        title,
        title_source,
    }
    Session {
        archived,
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Tip {
        end_reason,
    }
}
