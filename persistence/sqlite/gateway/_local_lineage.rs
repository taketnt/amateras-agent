//! Propagate an explicit lane handoff to all validated local segments.
use crate::persistence::sqlite::conversation::_store::{
    local::POLICY_PREFIX, local_lineage::validate_local_lineage, local_migration::LEGACY_PREFIX,
};
use rusqlite::{params, Connection, OptionalExtension, Result, Transaction};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

pub type Moved = BTreeMap<String, (String, String)>;
pub fn moved_receipts(db: &Connection, ids: Option<&[String]>) -> Result<Moved> {
    let mut stmt=db.prepare("SELECT substr(m.key,length(?1)+1),s.id,s.source FROM state_meta m JOIN sessions s
        ON s.id=CASE WHEN json_valid(m.value) THEN json_extract(m.value,'$.entry.session_id') END
        WHERE m.key GLOB ?1||'*' AND s.session_key IS NOT NULL AND s.source IS NOT NULL
        AND s.session_key IS NOT CASE WHEN json_valid(m.value) THEN json_extract(m.value,'$.route') END")?;
    let mut rows = stmt.query([POLICY_PREFIX])?;
    let mut out = Moved::new();
    while let Some(r) = rows.next()? {
        let target: String = r.get(1)?;
        if ids.is_none_or(|v| v.contains(&target)) {
            out.insert(r.get(0)?, (target, r.get(2)?));
        }
    }
    Ok(out)
}
fn rank(source: Option<&str>) -> usize {
    match source {
        None | Some("user") => 2,
        Some("llm") => 1,
        _ => 0,
    }
}
fn title_follows_head(tx: &Transaction<'_>, owner: &str, head: &str) -> Result<()> {
    if head == owner {
        return Ok(());
    }
    let title = |id: &str| {
        tx.query_row(
            "SELECT title,title_source,hidden FROM sessions WHERE id=?",
            [id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, bool>(2)?,
                ))
            },
        )
        .optional()
    };
    let (Some((Some(name), source, hidden)), Some((kept, other, _))) =
        (title(owner)?, title(head)?)
    else {
        return Ok(());
    };
    if name.is_empty() || (kept.is_some() && rank(other.as_deref()) >= rank(source.as_deref())) {
        return Ok(());
    }
    tx.execute(
        "UPDATE sessions SET title=NULL,title_source=NULL WHERE id=?",
        [owner],
    )?;
    tx.execute(
        "UPDATE sessions SET title=?,title_source=?,hidden=? WHERE id=?",
        params![name, source, hidden, head],
    )?;
    Ok(())
}
pub fn release_receipts(tx: &Transaction<'_>, owners: &Moved) -> Result<()> {
    for id in owners.keys() {
        tx.execute(
            "DELETE FROM state_meta WHERE key IN (?,?)",
            [
                format!("{POLICY_PREFIX}{id}"),
                format!("{LEGACY_PREFIX}{id}"),
            ],
        )?;
    }
    Ok(())
}
pub fn hand_off_conversations(tx: &Transaction<'_>, moved: &Moved) -> Result<Moved> {
    let mut handed = Moved::new();
    for (owner, (target, source)) in moved {
        let raw: Option<String> = tx
            .query_row(
                "SELECT value FROM state_meta WHERE key=?",
                [format!("{POLICY_PREFIX}{owner}")],
                |r| r.get(0),
            )
            .optional()?;
        let Some(v) = raw.and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
            continue;
        };
        if v["session_id"].as_str() != Some(owner.as_str())
            || validate_local_lineage(tx, &v).ok().as_ref() != Some(target)
        {
            continue;
        }
        let mut seen = HashSet::new();
        let segments: Vec<_> = std::iter::once(owner.as_str())
            .chain(
                v["lineage"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            )
            .filter(|s| seen.insert(*s))
            .collect();
        let Some(mut index) = segments.iter().position(|s| *s == target.as_str()) else {
            continue;
        };
        while index > 0
            && tx.query_row(
                "SELECT COALESCE(end_reason,'')='compression' FROM sessions WHERE id=?",
                [segments[index - 1]],
                |r| r.get::<_, bool>(0),
            )?
        {
            index -= 1;
        }
        for id in &segments {
            if *id == target.as_str() {
                continue;
            }
            if tx.execute("UPDATE sessions SET (session_key,source,user_id,chat_id,chat_type,thread_id,display_name,origin_json,transport_profile)=
                (SELECT session_key,source,user_id,chat_id,chat_type,thread_id,display_name,origin_json,transport_profile FROM sessions WHERE id=?1)
                WHERE id=?2 AND EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND source=?3)",params![target,id,source])?!=1 {
                return Err(rusqlite::Error::InvalidQuery);
            }
        }
        title_follows_head(tx, owner, segments[index])?;
        handed.insert(owner.clone(), (target.clone(), source.clone()));
    }
    release_receipts(tx, &handed)?;
    Ok(handed)
}
