//! Indexed keyword search and a substring fallback for CJK and explicit tool searches.
use super::{
    sql_common::in_one_read,
    uid_projection::{active, stored_rows, uid, visible, UidGroups},
};
use crate::persistence::{
    conversation::search::*,
    core::identity::{MessageId, SessionId},
};
use rusqlite::{params, Connection, Error, Result};
use serde_json::Value;
use std::collections::HashMap;

pub fn ensure_search_schema(db: &Connection) -> Result<()> {
    // Write triggers only touch a plain table. trusted_schema remains off.
    db.execute_batch("CREATE TABLE IF NOT EXISTS conversation_search_state(singleton INTEGER PRIMARY KEY CHECK(singleton=1),dirty INTEGER NOT NULL);
        INSERT OR IGNORE INTO conversation_search_state VALUES(1,1);
        CREATE TRIGGER IF NOT EXISTS conversation_search_insert AFTER INSERT ON messages BEGIN UPDATE conversation_search_state SET dirty=1 WHERE dirty=0;END;
        CREATE TRIGGER IF NOT EXISTS conversation_search_update AFTER UPDATE ON messages BEGIN UPDATE conversation_search_state SET dirty=1 WHERE dirty=0;END;
        CREATE TRIGGER IF NOT EXISTS conversation_search_delete AFTER DELETE ON messages BEGIN UPDATE conversation_search_state SET dirty=1 WHERE dirty=0;END;")
}
fn dirty(db: &Connection) -> Result<bool> {
    let present:bool=db.query_row("SELECT count(*)=2 FROM sqlite_master WHERE type='table' AND name IN ('conversation_search_state','conversation_search_fts')",[],|r|r.get(0))?;
    if !present {
        return Ok(true);
    }
    db.query_row(
        "SELECT dirty FROM conversation_search_state WHERE singleton=1",
        [],
        |r| r.get(0),
    )
}
pub fn fts_rebuild_status(db: &Connection) -> Result<Option<SearchIndexRebuildStatus>> {
    if !dirty(db)? {
        return Ok(None);
    }
    let n: i64 = db.query_row("SELECT count(*) FROM messages", [], |r| r.get(0))?;
    Ok(SearchIndexRebuildStatus::new(n, 0).ok())
}
pub fn rebuild_search_index(db: &Connection) -> Result<i64> {
    let tx = db.unchecked_transaction()?;
    ensure_search_schema(&tx)?;
    super::uid_projection::ensure_uid_index(&tx)?;
    tx.execute_batch("CREATE VIRTUAL TABLE IF NOT EXISTS conversation_search_fts USING fts5(content,tool_name,tool_calls);DELETE FROM conversation_search_fts;")?;
    let mut count = 0;
    {
        let mut q = tx.prepare("SELECT rowid,body FROM messages")?;
        let mut rows = q.query([])?;
        let mut add=tx.prepare("INSERT INTO conversation_search_fts(rowid,content,tool_name,tool_calls) VALUES(?,?,?,?)")?;
        while let Some(row) = rows.next()? {
            let value: Value =
                serde_json::from_str(&row.get::<_, String>(1)?).map_err(|_| Error::InvalidQuery)?;
            let (content, name, calls) = searchable(&value, false);
            add.execute(params![row.get::<_, i64>(0)?, content, name, calls])?;
            count += 1;
        }
    }
    tx.execute("UPDATE conversation_search_state SET dirty=0", [])?;
    tx.commit()?;
    Ok(count)
}
pub fn retry_deferred_search_recovery(db: &Connection) -> Result<bool> {
    if !dirty(db)? {
        return Ok(false);
    }
    match rebuild_search_index(db) {
        Ok(_) => Ok(true),
        Err(Error::SqliteFailure(_, Some(message))) if message.contains("no such module: fts5") => {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}
fn flatten_text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.into();
    }
    if let Some(a) = v.as_array() {
        let text = a
            .iter()
            .filter(|p| p["type"] == "text")
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if !text.trim().is_empty() {
            return text;
        }
        return "[multimodal content]".into();
    }
    String::new()
}
fn searchable(v: &Value, all_tools: bool) -> (String, String, String) {
    let mut text = flatten_text(&v["content"]);
    if v["role"] == "tool" && !all_tools {
        text = text
            .chars()
            .take(FTS_TOOL_CONTENT_PREFIX_CHARS as usize)
            .collect();
    }
    let name = v["tool_name"]
        .as_str()
        .or_else(|| v["name"].as_str())
        .unwrap_or_default()
        .to_owned();
    let calls = if v["tool_calls"].is_null() {
        String::new()
    } else {
        v["tool_calls"].to_string()
    };
    (text, name, calls)
}
fn cjk(ch: char) -> bool {
    matches!(ch as u32,0x3000..=0x30ff|0x3400..=0x9fff|0xac00..=0xd7af|0x20000..=0x2a6df)
}
fn tokens(query: &str) -> Vec<String> {
    let raw = query
        .chars()
        .take(MAX_SEARCH_QUERY_CHARS as usize)
        .collect::<String>();
    let mut out = vec![];
    let mut parts = raw.split('"');
    while let Some(chunk) = parts.next() {
        out.extend(
            chunk
                .split(|c: char| c.is_whitespace() || "(){}[]:^+~!|&\\\0".contains(c))
                .map(|t| t.trim_start_matches('*'))
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        );
        if let Some(phrase) = parts.next().map(str::trim).filter(|s| !s.is_empty()) {
            out.push(format!("\"{phrase}\""))
        }
    }
    out
}
pub fn or_relaxed_query(query: &str) -> Option<String> {
    let mut words = vec![];
    for word in tokens(query) {
        match word.to_uppercase().as_str() {
            "NOT" | "OR" => return None,
            "AND" | "NEAR" => continue,
            _ => {}
        }
        words.push(if !word.starts_with('"') && word.contains(['-', '.']) {
            format!("\"{word}\"")
        } else {
            word
        });
    }
    (words.len() > 1).then(|| words.join(" OR "))
}
struct Term {
    word: String,
    negative: bool,
    prefix: bool,
}
fn groups(query: &str) -> Vec<Vec<Term>> {
    let mut result = vec![];
    let mut group = Vec::new();
    let mut negative = false;
    for raw in tokens(query) {
        match raw.to_uppercase().as_str() {
            "AND" | "NEAR" => continue,
            "OR" => {
                result.push(std::mem::take(&mut group));
                negative = false;
            }
            "NOT" => negative = true,
            _ => {
                let word = raw
                    .trim_matches('"')
                    .trim_matches('*')
                    .trim()
                    .to_lowercase();
                if !word.is_empty() {
                    group.push(Term {
                        word,
                        negative,
                        prefix: raw.ends_with('*'),
                    });
                }
                negative = false;
            }
        }
    }
    result.push(group);
    result.retain(|g| g.iter().any(|t| !t.negative));
    result
}
fn ranked(db: &Connection, groups: &[Vec<Term>]) -> Result<HashMap<i64, (f64, String)>> {
    let mut expr = vec![];
    for group in groups {
        let mut clause = String::new();
        for term in group
            .iter()
            .filter(|t| !t.negative)
            .chain(group.iter().filter(|t| t.negative))
        {
            if !clause.is_empty() {
                clause.push_str(if term.negative { " NOT " } else { " AND " });
            }
            clause.push_str(&format!("\"{}\"", term.word.replace('"', "\"\"")));
            if term.prefix {
                clause.push('*');
            }
        }
        expr.push(format!("({clause})"));
    }
    let mut q=db.prepare("SELECT rowid,rank,snippet(conversation_search_fts,-1,'>>>','<<<','...',40) FROM conversation_search_fts WHERE conversation_search_fts MATCH ?")?;
    let rows = q.query_map([expr.join(" OR ")], |r| {
        Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))
    })?;
    rows.collect()
}
fn substring(row: &Value, all_tools: bool, groups: &[Vec<Term>]) -> Option<(f64, String)> {
    let (text, tool, calls) = searchable(row, all_tools);
    let lower = [
        text.to_lowercase(),
        tool.to_lowercase(),
        calls.to_lowercase(),
    ];
    let group = groups.iter().find(|group| {
        group
            .iter()
            .all(|term| lower.iter().any(|field| field.contains(&term.word)) != term.negative)
    })?;
    let anchor = group
        .iter()
        .filter(|term| !term.negative)
        .filter_map(|term| lower[0].find(&term.word))
        .min()
        .unwrap_or_default();
    let start = lower[0][..anchor].chars().count().saturating_sub(40);
    Some((0.0, text.chars().skip(start).take(120).collect()))
}
fn hidden(v: &Value) -> bool {
    v["display_kind"] == "hidden" || v["display_metadata"]["model_only"] == true
}
fn owner_filter(
    o: &SearchMessagesOptions,
    sid: &str,
    source: Option<&str>,
    start: Option<f64>,
) -> bool {
    if o.session_ids
        .as_ref()
        .is_some_and(|ids| !ids.iter().any(|s| s == sid))
        || o.compacted_in_session
            .as_ref()
            .is_some_and(|ids| !ids.iter().any(|s| s == sid))
    {
        return false;
    }
    if o.source_filter
        .as_ref()
        .is_some_and(|a| !a.iter().any(|s| Some(s.as_str()) == source))
        || o.exclude_sources
            .as_ref()
            .is_some_and(|a| a.iter().any(|s| Some(s.as_str()) == source))
    {
        return false;
    }
    o.after_ts
        .is_none_or(|t| start.is_some_and(|n| n >= t as f64))
        && o.before_ts
            .is_none_or(|t| start.is_some_and(|n| n < t as f64))
}
pub fn search_messages(
    db: &Connection,
    query: &str,
    o: &SearchMessagesOptions,
) -> Result<Vec<SearchHit>> {
    if o.fields.as_ref().is_some_and(|fields| {
        fields
            .iter()
            .any(|f| !SEARCH_RESULT_FIELDS.contains(&f.as_str()))
    }) {
        return Err(Error::InvalidQuery);
    }
    let groups = groups(query);
    if groups.is_empty() || o.limit == 0 {
        return Ok(vec![]);
    }
    let wants = |name: &str| {
        o.fields
            .as_ref()
            .is_none_or(|a| a.iter().any(|f| f == name))
    };
    let all_tools = o
        .role_filter
        .as_ref()
        .is_some_and(|a| a.iter().any(|r| r == "tool"));
    in_one_read(db, |db| {
        let matches = if !all_tools && !query.chars().any(cjk) && !dirty(db)? {
            ranked(db, &groups).ok()
        } else {
            None
        };
        let mut q = db.prepare(
            "SELECT id,source,model,started_at,user_id,chat_id,chat_type FROM sessions ORDER BY id",
        )?;
        let mut sessions = q.query([])?;
        let mut hits = Vec::new();
        while let Some(session) = sessions.next()? {
            let sid: String = session.get(0)?;
            let source: Option<String> = session.get(1)?;
            let model: Option<String> = session.get(2)?;
            let started: Option<f64> = session.get(3)?;
            if !owner_filter(o, &sid, source.as_deref(), started) {
                continue;
            }
            if let Some(scope) = &o.sender_scope {
                if !scope.admits(
                    source.as_deref(),
                    session.get::<_, Option<String>>(4)?.as_deref(),
                    session.get::<_, Option<String>>(5)?.as_deref(),
                    session.get::<_, Option<String>>(6)?.as_deref(),
                ) {
                    continue;
                }
            }
            if let Some(index) = &matches {
                let mut ids = db.prepare("SELECT rowid FROM messages WHERE session_id=?")?;
                let mut rows = ids.query([&sid])?;
                let mut found = false;
                while let Some(r) = rows.next()? {
                    if index.contains_key(&r.get::<_, i64>(0)?) {
                        found = true;
                        break;
                    }
                }
                if !found {
                    continue;
                }
            }
            let mut rows = stored_rows(db, &sid)?;
            rows.retain(|r| !hidden(r));
            let rows = if o.compacted_in_session.is_some() {
                rows.iter()
                    .filter(|r| {
                        !active(r)
                            && (visible(r)
                                || uid(r).is_some()
                                    && rows.iter().any(|other| {
                                        visible(other)
                                            && uid(other) == uid(r)
                                            && r["content"] != other["content"]
                                    }))
                    })
                    .cloned()
                    .collect()
            } else if o.include_inactive {
                rows
            } else {
                UidGroups::new(&rows).project(&rows)
            };
            for (i, row) in rows.iter().enumerate() {
                let id = row["_row_id"].as_i64().ok_or(Error::InvalidQuery)?;
                let role = row["role"].as_str().unwrap_or_default();
                if o.role_filter
                    .as_ref()
                    .is_some_and(|a| !a.is_empty() && !a.iter().any(|r| r == role))
                {
                    continue;
                }
                let Some((rank, snippet)) = (match &matches {
                    Some(m) => m.get(&id).cloned(),
                    None => substring(row, all_tools, &groups),
                }) else {
                    continue;
                };
                let ts = row["timestamp"].as_f64();
                let context = if wants("context") {
                    rows[i.saturating_sub(1)..(i + 2).min(rows.len())]
                        .iter()
                        .map(|r| SearchContext {
                            role: r["role"].as_str().unwrap_or_default().to_string(),
                            content: flatten_text(&r["content"]).chars().take(200).collect(),
                        })
                        .collect()
                } else {
                    vec![]
                };
                let hit = SearchHit {
                    message_id: wants("id").then_some(MessageId(id)),
                    session_id: wants("session_id").then(|| SessionId(sid.clone())),
                    role: wants("role").then(|| role.to_string()),
                    snippet: wants("snippet").then_some(snippet),
                    timestamp: ts.filter(|_| wants("timestamp")),
                    tool_name: row["tool_name"]
                        .as_str()
                        .or_else(|| row["name"].as_str())
                        .filter(|_| wants("tool_name"))
                        .map(str::to_owned),
                    source: source.clone().filter(|_| wants("source")),
                    model: model.clone().filter(|_| wants("model")),
                    session_started: started.filter(|_| wants("session_started")),
                    context,
                };
                hits.push((rank, ts.unwrap_or_default(), id, hit));
            }
        }
        hits.sort_by(|a, b| {
            if all_tools {
                let order = a.1.total_cmp(&b.1).then_with(|| a.2.cmp(&b.2));
                return if o.sort == SearchSort::Oldest {
                    order
                } else {
                    order.reverse()
                };
            }
            match o.sort {
                SearchSort::Relevance => a.0.total_cmp(&b.0).then_with(|| b.1.total_cmp(&a.1)),
                SearchSort::Newest => b.1.total_cmp(&a.1).then_with(|| a.0.total_cmp(&b.0)),
                SearchSort::Oldest => a.1.total_cmp(&b.1).then_with(|| a.0.total_cmp(&b.0)),
            }
            .then_with(|| a.2.cmp(&b.2))
        });
        Ok(hits
            .into_iter()
            .skip(usize::try_from(o.offset.max(0)).unwrap_or(usize::MAX))
            .take(usize::try_from(o.limit).unwrap_or(usize::MAX))
            .map(|(_, _, _, h)| h)
            .collect())
    })
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct BackfillProgress {
        phase: String,
        total: i64 => 0,
        indexed: i64 => 0,
    }
}

pub fn lookup_fts_order_by(key: &str) -> Option<&'static str> {
    match key {
        "newest" => Some("ORDER BY m.timestamp DESC, rank"),
        "oldest" => Some("ORDER BY m.timestamp ASC, rank"),
        _ => None,
    }
}

crate::native::patterns::compiled!(LIKE_TOKEN_PATTERN, r#""[^"]+"|\S+"#);

crate::native::patterns::compiled!(QUOTED_PHRASE_PATTERN, r#""[^"]*""#);

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        id || "",
        lineage_root_id ["_lineage_root_id"] || "",
    }
}

pub const OPTIMIZE_CHUNK_ATTEMPTS: usize = 3;
pub const VACUUM_TICK_S: f64 = 1.0;
pub const HOLDER_SCAN_INTERVAL_S: f64 = 2.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        fts_rebuild_high_water,
        fts_rebuild_progress || 0,
    }
}

crate::native::inputs::required! {
    Filters {
        role_filter,
        source_filter,
    }
    Match {
        id,
    }
    Primitive {
        window,
    }
    Route {
        after_ts,
        before_ts,
        compacted_in_session,
        exclude_sources,
        include_inactive,
        limit,
        offset,
        role_filter,
        sender_scope,
        session_ids,
        source_filter,
    }
    Row {
        content,
        id,
        match_id,
        role,
    }
    St {
        indexed,
        total,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ResultFields {
        context ["context"],
    }
    RoleFilter {
        tool ["tool"],
    }
}

crate::native::inputs::edits! {
    Match {
        pop_content remove ["content"] => null,
    }
}

crate::native::inputs::assign! {
    Match {
        set_context ["context"],
    }
}
