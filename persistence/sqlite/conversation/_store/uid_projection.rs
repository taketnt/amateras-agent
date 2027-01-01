//! Resolve logical message occurrences independently for each stored segment.
use rusqlite::{Connection, Result};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const UID_INDEX: &str = "idx_messages_session_any_uid";
pub fn has_uid_index(db: &Connection) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
        [UID_INDEX],
        |r| r.get(0),
    )
}

pub fn ensure_uid_index(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_messages_session_any_uid
        ON messages(session_id,json_extract(body,'$.message_uid')) WHERE json_valid(body);",
    )
}

pub fn create_uid_index_if_empty(db: &Connection) -> Result<bool> {
    if db.query_row("SELECT EXISTS(SELECT 1 FROM messages)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        return Ok(false);
    }
    ensure_uid_index(db)?;
    Ok(true)
}

pub(crate) fn uid(v: &Value) -> Option<&str> {
    v["message_uid"].as_str().filter(|s| !s.is_empty())
}
pub(crate) fn active(v: &Value) -> bool {
    v["active"].is_null() || flag(&v["active"])
}
pub(crate) fn flag(v: &Value) -> bool {
    v == true || v == 1
}
pub(crate) fn visible(v: &Value) -> bool {
    active(v) || flag(&v["compacted"])
}
pub(crate) fn id(v: &Value) -> Option<i64> {
    v["_row_id"].as_i64().or_else(|| v["id"].as_i64())
}

pub fn is_occurrence(row: &Value) -> bool {
    if !visible(row) || uid(row).is_none() || flag(&row["_compressed_summary"]) {
        return false;
    }
    let raw = &row["display_metadata"];
    let parsed = raw
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let meta = parsed.as_ref().unwrap_or(raw);
    if flag(&meta["model_only"])
        || meta
            .to_string()
            .contains("compaction_inflight_task_restatement")
    {
        return false;
    }
    !row["content"].as_str().is_some_and(|s| {
        s.chars()
            .take(350)
            .collect::<String>()
            .contains("[STILL IN PROGRESS")
    })
}

#[derive(Debug)]
pub struct Group {
    pub first_id: i64,
    pub min_ts: Option<f64>,
    pub live_ids: HashSet<i64>,
    pub count: usize,
}

impl Group {
    pub fn new(first_id: i64) -> Self {
        Self {
            first_id,
            min_ts: None,
            live_ids: HashSet::new(),
            count: 0,
        }
    }
    pub fn add(&mut self, id: i64, ts: Option<f64>, live: bool) {
        self.count += 1;
        self.first_id = self.first_id.min(id);
        if let Some(t) = ts.filter(|t| t.is_finite()) {
            self.min_ts = Some(self.min_ts.map_or(t, |old| old.min(t)));
        }
        if live {
            self.live_ids.insert(id);
        }
    }
}

pub fn choose(group: &Group, id: i64) -> (bool, Option<i64>) {
    if group.live_ids.len() > 1 {
        return (group.live_ids.contains(&id), Some(id));
    }
    if id != group.first_id {
        return (false, None);
    }
    (
        true,
        Some(group.live_ids.iter().next().copied().unwrap_or(id)),
    )
}

pub fn with_timestamp(mut row: Value, t: Option<f64>) -> Value {
    if let Some(t) = t.filter(|x| x.is_finite()) {
        row["timestamp"] = Value::from(t);
    }
    row
}

pub(crate) fn stored_rows(db: &Connection, sid: &str) -> Result<Vec<Value>> {
    let mut q = db.prepare("SELECT rowid,body FROM messages WHERE session_id=?1 ORDER BY rowid")?;
    let rows = q.query_map([sid], |r| {
        let mut v: Value = serde_json::from_str(&r.get::<_, String>(1)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        if !v.is_object() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        v["_row_id"] = Value::from(r.get::<_, i64>(0)?);
        v["session_id"] = Value::from(sid);
        Ok(v)
    })?;
    rows.collect()
}

#[derive(Default)]
pub struct UidGroups {
    pub groups: HashMap<(String, String), Group>,
    latest: HashMap<(String, String), (i64, bool)>,
}

fn key(v: &Value) -> Option<(String, String)> {
    Some((
        v["session_id"].as_str().unwrap_or_default().to_string(),
        uid(v)?.to_string(),
    ))
}

impl UidGroups {
    pub fn new(rows: &[Value]) -> Self {
        let mut out = Self::default();
        for row in rows {
            let (Some(k), Some(rid)) = (key(row), id(row)) else {
                continue;
            };
            let last = out.latest.entry(k.clone()).or_insert((rid, visible(row)));
            if rid > last.0 {
                *last = (rid, visible(row));
            }
            if is_occurrence(row) {
                out.groups.entry(k).or_insert_with(|| Group::new(rid)).add(
                    rid,
                    row["timestamp"].as_f64(),
                    active(row),
                );
            }
        }
        out
    }

    pub fn recall_visible(&self, v: &Value) -> bool {
        active(v)
            || (visible(v)
                && key(v)
                    .and_then(|k| self.latest.get(&k))
                    .is_none_or(|(_, shown)| *shown))
    }

    pub fn project(&self, rows: &[Value]) -> Vec<Value> {
        let by_id: HashMap<_, _> = rows
            .iter()
            .filter_map(|v| Some(((v["session_id"].as_str(), id(v)?), v)))
            .collect();
        let mut out = Vec::new();
        for row in rows {
            let Some(rid) = id(row) else {
                continue;
            };
            if !self.recall_visible(row) {
                continue;
            }
            if !active(row) && row["display_order"].as_i64().is_some_and(|n| n > rid) {
                continue;
            }
            let Some(g) = key(row)
                .and_then(|k| self.groups.get(&k))
                .filter(|_| is_occurrence(row))
            else {
                out.push(row.clone());
                continue;
            };
            let (take, chosen) = choose(g, rid);
            if !take {
                continue;
            }
            let mut shown = by_id
                .get(&(row["session_id"].as_str(), chosen.unwrap_or(rid)))
                .copied()
                .unwrap_or(row)
                .clone();
            if let Some(order) = row.get("display_order") {
                shown["display_order"] = order.clone();
            }
            if g.live_ids.len() <= 1 {
                shown = with_timestamp(shown, g.min_ts);
            }
            out.push(shown);
        }
        out
    }
}

pub fn resolve_uid_rows(db: &Connection, sid: &str) -> Result<Vec<Value>> {
    let rows = stored_rows(db, sid)?;
    Ok(UidGroups::new(&rows).project(&rows))
}

pub fn with_earliest_timestamps(db: &Connection, sid: &str, rows: &mut [Value]) -> Result<()> {
    let groups = UidGroups::new(&stored_rows(db, sid)?);
    for row in rows {
        if !is_occurrence(row) {
            continue;
        }
        if let Some(g) = uid(row).and_then(|u| groups.groups.get(&(sid.to_owned(), u.to_owned()))) {
            if g.live_ids.len() <= 1 {
                if let Some(t) = g.min_ts {
                    row["timestamp"] = Value::from(t);
                }
            }
        }
    }
    Ok(())
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    Group {
        first_id,
        min_ts => null,
        live_ids => [],
        count => 0,
    }
}

crate::native::inputs::required! {
    Current {
        active,
    }
    Row {
        active,
        compacted,
        content,
        display_metadata,
        display_order,
        id,
        message_uid,
        session_id,
        timestamp,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Keys {
        compacted ["compacted"],
        message_uid ["message_uid"],
    }
}

crate::native::inputs::assign! {
    Shown {
        set_timestamp ["timestamp"],
    }
}
