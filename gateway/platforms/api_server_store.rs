//! Transcript access for a caller-authorized session resolved by the gateway.
use crate::persistence::{
    conversation::messages::{TranscriptCursor, TranscriptRead, TranscriptView},
    sqlite::conversation::_store::transcript_paging::get_messages_page,
};
use rusqlite::Connection;
use serde_json::{json, Value};

pub fn message_response(source: &Value) -> Value {
    let row = super::api_server::project_client_message(source);
    let mut result = json!({});
    for name in [
        "id",
        "session_id",
        "role",
        "content",
        "tool_call_id",
        "tool_calls",
        "tool_name",
        "timestamp",
        "token_count",
        "finish_reason",
        "reasoning",
        "reasoning_content",
        "display_kind",
        "content_truncated",
        "content_bytes",
        "content_chars",
    ] {
        if let Some(value) = row.get(name) {
            result[name] = value.clone()
        }
    }
    if let Some(id) = source["_row_id"].as_i64() {
        result["id"] = json!(id)
    }
    result
}
pub fn forked_messages(rows: &[Value]) -> Vec<Value> {
    let mut rows = rows.to_vec();
    for row in &mut rows {
        if row["role"] == "assistant" {
            if let Some(metadata) = row
                .get_mut("display_metadata")
                .and_then(Value::as_object_mut)
            {
                metadata.remove("model_only");
                if metadata.is_empty() {
                    row["display_metadata"] = Value::Null
                }
            }
        }
    }
    rows
}
fn integer(raw: &Value) -> Result<Option<i64>, &'static str> {
    if raw.is_null() {
        return Ok(None);
    }
    raw.as_i64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|v| *v >= 0)
        .map(Some)
        .ok_or("invalid_pagination")
}
pub fn transcript_read(query: &Value) -> Result<TranscriptRead, &'static str> {
    let order = query["order"].as_str();
    if !matches!(order, None | Some("oldest" | "latest")) {
        return Err("invalid_pagination");
    }
    let requested = integer(&query["limit"])?;
    let offset = integer(&query["offset"])?.unwrap_or(0);
    let preview = if query["tool_preview_chars"] == "" {
        None
    } else {
        integer(&query["tool_preview_chars"])?
    };
    if preview.is_some_and(|n| !(1..=65536).contains(&n)) {
        return Err("invalid_pagination");
    }
    let include = query["include_compacted"] == true
        || query["include_compacted"].as_str().is_some_and(|s| {
            matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
        });
    let view = if include {
        TranscriptView::Display
    } else {
        TranscriptView::Active
    };
    let cursor = if let Some(raw) = query.get("before_cursor").filter(|v| !v.is_null()) {
        if order == Some("oldest") || offset != 0 {
            return Err("invalid_pagination");
        }
        let c = TranscriptCursor::decode(raw.as_str().ok_or("invalid_pagination")?)
            .map_err(|_| "invalid_pagination")?;
        if c.view != view {
            return Err("invalid_pagination");
        }
        Some(c)
    } else {
        None
    };
    let latest =
        order == Some("latest") || cursor.is_some() || (order.is_none() && requested.is_none());
    Ok(TranscriptRead {
        view,
        latest,
        limit: Some(requested.unwrap_or(500).min(500)),
        offset,
        after_id: None,
        before_cursor: cursor,
        include_lineage: true,
        tool_preview_chars: preview,
        extra_whole_tool_names: Default::default(),
    })
}
pub fn read_session_messages_response(
    db: &Connection,
    sid: &str,
    query: &Value,
) -> Result<Value, &'static str> {
    let read = transcript_read(query)?;
    let page = get_messages_page(db, sid, &read).map_err(|e| match e {
        rusqlite::Error::InvalidQuery => "invalid_pagination",
        _ => "storage_unavailable",
    })?;
    let mut pagination = json!({"limit":read.limit,"offset":read.offset,
        "order":if read.latest{"latest"}else{"oldest"},"returned":page.rows.len()});
    if read.latest {
        pagination["has_more"] = json!(page.has_more);
        pagination["next_cursor"] = json!(page
            .next_cursor
            .as_ref()
            .map(TranscriptCursor::encode)
            .transpose()?);
    }
    Ok(
        json!({"object":"list","session_id":sid,"data":page.rows.iter().map(message_response).collect::<Vec<_>>(),"pagination":pagination}),
    )
}
pub fn read_session_single_message_response(
    db: &Connection,
    sid: &str,
    id: i64,
) -> Result<Value, &'static str> {
    if id <= 0 {
        return Err("message_not_found");
    }
    let mut read = transcript_read(&json!({"include_compacted":true,"order":"latest"}))?;
    loop {
        let page = get_messages_page(db, sid, &read).map_err(|_| "storage_unavailable")?;
        if let Some(row) = page
            .rows
            .iter()
            .find(|row| row["_row_id"].as_i64().or_else(|| row["id"].as_i64()) == Some(id))
        {
            return Ok(
                json!({"object":"amateras.message","session_id":sid,"data":message_response(row)}),
            );
        }
        if !page.has_more {
            return Err("message_not_found");
        }
        let next = page.next_cursor.ok_or("invalid_pagination")?;
        if read.before_cursor.as_ref() == Some(&next) {
            return Err("invalid_pagination");
        }
        read.before_cursor = Some(next);
    }
}

crate::native::inputs::fields! {
    Message {
        display_metadata,
        role,
    }
}

crate::native::inputs::assign! {
    Message {
        set_display_metadata ["display_metadata"],
    }
    Pagination {
        set_has_more ["has_more"],
        set_next_cursor ["next_cursor"],
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_assistant ["role"] eq => "assistant",
    }
}

// HTTP sessions share the local gateway's authenticated namespace. Store
// prompts separately from the client document and retain deleted IDs as fences.
use super::api_server_run_idempotency::Store;
use super::api_server_runs::{now, Failure};
use rusqlite::{params, OptionalExtension};

const UNAVAILABLE: Failure = (503, "session_db_unavailable");
const MISSING: Failure = (404, "session_not_found");
const INVALID_ID: Failure = (400, "invalid_session_id");
const INVALID_TITLE: Failure = (400, "invalid_title");
const INVALID_FIELD: Failure = (400, "invalid_session_field");
type Api<T> = Result<T, Failure>;

trait StorageResult<T> {
    fn stored(self) -> Api<T>;
}
impl<T> StorageResult<T> for rusqlite::Result<T> {
    fn stored(self) -> Api<T> {
        self.map_err(|_| UNAVAILABLE)
    }
}
pub(super) fn session_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "
    CREATE TABLE IF NOT EXISTS api_sessions(
        scope TEXT NOT NULL, id TEXT NOT NULL, doc TEXT, prompt TEXT,
        PRIMARY KEY(scope,id));
    CREATE UNIQUE INDEX IF NOT EXISTS api_session_titles ON api_sessions(
        scope,json_extract(doc,'$.title')) WHERE doc IS NOT NULL;
    CREATE INDEX IF NOT EXISTS api_session_activity ON api_sessions(
        scope,json_extract(doc,'$.last_active') DESC,id) WHERE doc IS NOT NULL;
    CREATE TABLE IF NOT EXISTS api_session_responses(
        scope TEXT NOT NULL,session_id TEXT NOT NULL,response_id TEXT NOT NULL,
        PRIMARY KEY(scope,response_id));
    CREATE INDEX IF NOT EXISTS api_session_responses_by_session ON api_session_responses(scope,session_id);
    CREATE TRIGGER IF NOT EXISTS remove_session_response AFTER DELETE ON stored_responses
    BEGIN
        DELETE FROM api_session_responses WHERE scope=OLD.scope AND response_id=OLD.id;
    END;
    CREATE TABLE IF NOT EXISTS api_session_models(
        scope TEXT NOT NULL, session_id TEXT NOT NULL, options TEXT NOT NULL,
        PRIMARY KEY(scope,session_id));
    CREATE TABLE IF NOT EXISTS api_messages(
        id INTEGER PRIMARY KEY AUTOINCREMENT, scope TEXT NOT NULL,
        session_id TEXT NOT NULL, role TEXT NOT NULL, content TEXT NOT NULL,
        timestamp REAL NOT NULL);
    CREATE INDEX IF NOT EXISTS api_history ON api_messages(scope,session_id,id);",
    )?;
    let known = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('api_messages') WHERE name='author')",
        [],
        |r| r.get::<_, bool>(0),
    )?;
    if !known {
        db.execute("ALTER TABLE api_messages ADD COLUMN author TEXT", [])?;
    }
    Ok(())
}

fn decode_component(raw: &str, query: bool) -> Api<String> {
    let error = (400, "invalid_encoding");
    let mut bytes = raw.bytes();
    let mut result = Vec::new();
    while let Some(b) = bytes.next() {
        result.push(match b {
            b'%' => {
                let mut digit = || {
                    bytes
                        .next()
                        .and_then(|n| (n as char).to_digit(16))
                        .ok_or(error)
                };
                (digit()? * 16 + digit()?) as u8
            }
            b'+' if query => b' ',
            _ => b,
        });
    }
    String::from_utf8(result).map_err(|_| error)
}
fn parse_query(raw: &str) -> Api<Value> {
    let mut out = json!({});
    for pair in raw.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_component(k, true)?;
        if out.get(&key).is_none() {
            out[key] = decode_component(v, true)?.into();
        }
    }
    Ok(out)
}
pub(super) fn check_id(id: &str) -> Api<()> {
    if id.is_empty()
        || id.len() > 256
        || id.trim() != id
        || matches!(id, "." | "..")
        || id.contains(['/', '\\', '?', '#', '%'])
        || id.chars().any(char::is_control)
    {
        Err(INVALID_ID)
    } else {
        Ok(())
    }
}
fn session_title(raw: &Value) -> Api<Option<String>> {
    if raw.is_null() {
        return Ok(None);
    }
    crate::persistence::sqlite::conversation::_store::titles::sanitize_title(Some(
        raw.as_str().ok_or(INVALID_TITLE)?,
    ))
    .map_err(|_| INVALID_TITLE)
}
fn source(raw: &Value) -> String {
    let s = raw.as_str().unwrap_or_default().trim().to_ascii_lowercase();
    match s.as_str() {
        "browser" => "hermes_browser".into(),
        "cli" | "desktop" | "dashboard" | "telegram" | "discord" | "slack" | "hermes_browser" => s,
        _ => "api_server".into(),
    }
}
fn session_value(raw: String) -> Api<Value> {
    serde_json::from_str::<Value>(&raw)
        .ok()
        .filter(Value::is_object)
        .ok_or(UNAVAILABLE)
}
fn live_doc(db: &Connection, scope: &str, id: &str) -> Api<Value> {
    let raw = db
        .query_row(
            "SELECT doc FROM api_sessions WHERE scope=? AND id=? AND doc IS NOT NULL",
            params![scope, id],
            |r| r.get(0),
        )
        .optional()
        .stored()?
        .ok_or(MISSING)?;
    session_value(raw)
}
fn title_free(db: &Connection, scope: &str, id: &str, title: &Value) -> Api<bool> {
    let Some(name) = title.as_str() else {
        return Ok(true);
    };
    db.query_row("SELECT NOT EXISTS(SELECT 1 FROM api_sessions WHERE scope=? AND id!=? AND doc IS NOT NULL AND json_extract(doc,'$.title')=?)",params![scope,id,name],|r|r.get(0)).stored()
}
fn save_doc(db: &Connection, scope: &str, id: &str, doc: &Value) -> Api<()> {
    if !title_free(db, scope, id, &doc["title"])? {
        return Err(INVALID_TITLE);
    }
    let changed = db
        .execute(
            "UPDATE api_sessions SET doc=? WHERE scope=? AND id=? AND doc IS NOT NULL",
            params![doc.to_string(), scope, id],
        )
        .stored()?;
    if changed != 1 {
        return Err(MISSING);
    }
    Ok(())
}
fn patch(db: &Connection, scope: &str, id: &str, mut doc: Value, body: &Value) -> Api<Value> {
    let fields = body.as_object().ok_or(INVALID_FIELD)?;
    for (key, v) in fields {
        match key.as_str() {
            "title" => doc["title"] = json!(session_title(v)?),
            "pinned" | "hidden" | "archived" | "unread" => {
                doc[key] = v.as_bool().ok_or(INVALID_FIELD)?.into();
            }
            "end_reason" => {
                let reason = v.as_str().ok_or(INVALID_FIELD)?.trim();
                if !reason.is_empty() && doc["ended_at"].is_null() {
                    doc["ended_at"] = now().into();
                    doc["end_reason"] = reason.into();
                }
            }
            _ => return Err((400, "unsupported_session_field")),
        }
    }
    if body["pinned"] == true {
        doc["hidden"] = false.into();
    } else if body["hidden"] == true {
        doc["pinned"] = false.into();
    }
    save_doc(db, scope, id, &doc)?;
    Ok(doc)
}

fn create(db: &Connection, scope: &str, body: &Value, parent: Option<Value>) -> Api<Value> {
    let fields = body.as_object().ok_or(INVALID_FIELD)?;
    for key in fields.keys() {
        if !matches!(key.as_str(), "id" | "session_id" | "title")
            && (parent.is_some() || !matches!(key.as_str(), "source" | "system_prompt"))
        {
            return Err((400, "unsupported_session_field"));
        }
    }
    let stamp = now();
    let id = match body.get("id").or_else(|| body.get("session_id")) {
        Some(value) => value.as_str().ok_or(INVALID_ID)?.trim().to_owned(),
        None => db
            .query_row(
                "SELECT 'api_'||?||'_'||lower(hex(randomblob(8)))",
                [stamp as u64],
                |r| r.get(0),
            )
            .stored()?,
    };
    check_id(&id)?;
    if let Some(deleted) = db
        .query_row(
            "SELECT doc IS NULL FROM api_sessions WHERE scope=? AND id=?",
            params![scope, id],
            |r| r.get::<_, bool>(0),
        )
        .optional()
        .stored()?
    {
        return Err((
            409,
            if deleted {
                "session_deleted"
            } else {
                "session_exists"
            },
        ));
    }
    let mut title = json!(session_title(&body["title"])?);
    let prompt = if let Some(old) = &parent {
        if body["title"].is_null() {
            let base = old["title"].as_str().unwrap_or("fork");
            for i in 2u64.. {
                let suffix = format!(" #{i}");
                title = format!(
                    "{}{}",
                    base.chars().take(100 - suffix.len()).collect::<String>(),
                    suffix
                )
                .into();
                if title_free(db, scope, &id, &title)? {
                    break;
                }
            }
        }
        db.query_row(
            "SELECT prompt FROM api_sessions WHERE scope=? AND id=?",
            params![scope, old["id"].as_str()],
            |r| r.get::<_, Option<String>>(0),
        )
        .stored()?
    } else {
        match body.get("system_prompt") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_str().ok_or((400, "invalid_system_prompt"))?.to_owned()),
        }
    };
    if !title_free(db, scope, &id, &title)? {
        return Err(INVALID_TITLE);
    }
    let mut doc = json!({"id":id,"title":title,"source":source(&body["source"]),"parent_session_id":null,
        "started_at":stamp,"last_active":stamp,"ended_at":null,"end_reason":null,"preview":null,
        "pinned":false,"archived":false,"hidden":false,"unread":false,"message_count":0,"tool_call_count":0,
        "input_tokens":0,"output_tokens":0,"api_call_count":0,"has_model_config":false,
        "has_system_prompt":prompt.as_ref().is_some_and(|s|!s.is_empty()),"is_internal_child":false});
    if let Some(mut old) = parent {
        let prior = old["id"].as_str().ok_or(UNAVAILABLE)?.to_owned();
        doc["parent_session_id"] = prior.clone().into();
        doc["preview"] = old["preview"].clone();
        if old["has_model_config"] == true {
            let copied = db
                .execute(
                    "INSERT INTO api_session_models(scope,session_id,options)
                SELECT scope,?,options FROM api_session_models WHERE scope=? AND session_id=?",
                    params![id, scope, prior],
                )
                .stored()?;
            if copied != 1 {
                return Err(UNAVAILABLE);
            }
            doc["model"] = old["model"].clone();
            doc["has_model_config"] = true.into();
        }
        doc["message_count"]=db.execute("INSERT INTO api_messages(scope,session_id,role,content,timestamp,author)
            SELECT scope,?1,role,content,timestamp,author FROM api_messages WHERE scope=?2 AND session_id=?3 ORDER BY id",
            params![id,scope,prior]).stored()?.into();
        if old["ended_at"].is_null() {
            old["end_reason"] = "branched".into();
            old["ended_at"] = stamp.into();
            save_doc(db, scope, &prior, &old)?;
        }
    }
    db.execute(
        "INSERT INTO api_sessions(scope,id,doc,prompt) VALUES(?,?,?,?)",
        params![scope, id, doc.to_string(), prompt],
    )
    .stored()?;
    Ok(doc)
}

fn list(db: &Connection, scope: &str, q: &Value) -> Api<Value> {
    let number = |key: &str, default: i64, max: i64| {
        q[key]
            .as_str()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|n| *n >= 0)
            .unwrap_or(default)
            .min(max)
    };
    let limit = number("limit", 50, 200);
    let offset = number("offset", 0, 1_000_000);
    let text = |k: &str| q[k].as_str().map(str::trim).filter(|s| !s.is_empty());
    let title = text("title");
    let hidden = title.is_some()
        && super::api_server_request_options::coerce_request_bool(&q["include_hidden"], false);
    let source = text("source");
    let mut stmt=db.prepare("WITH visible AS (
        SELECT id,doc,json_extract(doc,'$.last_active') AS activity,json_extract(doc,'$.pinned') AS pin
        FROM api_sessions WHERE scope=?1 AND doc IS NOT NULL AND json_extract(doc,'$.archived')=0
        AND (?2 OR json_extract(doc,'$.hidden')=0)
        AND (?3 IS NULL OR json_extract(doc,'$.title')=?3)
        AND (?4 IS NULL OR json_extract(doc,'$.source')=?4)
        ), windowed AS (SELECT * FROM visible WHERE pin=0 ORDER BY activity DESC,id LIMIT ?5 OFFSET ?6)
        SELECT doc,pin,activity,id FROM windowed UNION ALL
        SELECT doc,pin,activity,id FROM visible WHERE pin=1 ORDER BY pin DESC,activity DESC,id").stored()?;
    let mut data = vec![];
    let mut count = 0;
    for row in stmt
        .query_map(params![scope, hidden, title, source, limit, offset], |r| {
            r.get::<_, String>(0)
        })
        .stored()?
    {
        let doc = session_value(row.stored()?)?;
        if doc["pinned"] != true {
            count += 1;
        }
        data.push(doc);
    }
    Ok(json!({"object":"list","data":data,"limit":limit,"offset":offset,"has_more":count>=limit}))
}
// SQLite preserves the storage class in the existing TEXT column. A BLOB
// denotes a structured user message, never infer a type from a string's JSON.
fn stored_content(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Value> {
    match row.get_ref(index)? {
        rusqlite::types::ValueRef::Blob(raw) => {
            let value: Value =
                serde_json::from_slice(raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
            if !value.is_array() {
                return Err(rusqlite::Error::InvalidQuery);
            }
            Ok(value)
        }
        _ => row.get::<_, String>(index).map(Value::String),
    }
}
fn messages(db: &Connection, scope: &str, id: &str, q: &Value, single: Option<&str>) -> Api<Value> {
    use crate::persistence::core::identity::MessageId;
    let missing = (404, "message_not_found");
    let invalid = (400, "invalid_pagination");
    let read = transcript_read(q).map_err(|_| invalid)?;
    let requested = single
        .map(|s| s.parse::<i64>().ok().filter(|n| *n > 0).ok_or(missing))
        .transpose()?;
    let limit = read.limit.unwrap_or(500);
    let before = if let Some(cursor) = &read.before_cursor {
        if cursor.lineage_tag != TranscriptCursor::lineage_tag_for(id)
            || cursor.position != cursor.durable_id.0
        {
            return Err(invalid);
        }
        // A session identifier can exist in more than one credential scope.
        // Accept a page boundary only when the referenced row belongs here.
        let present = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM api_messages WHERE scope=? AND session_id=? AND id=?)",
                params![scope, id, cursor.position],
                |r| r.get::<_, bool>(0),
            )
            .stored()?;
        if !present {
            return Err(invalid);
        }
        Some(cursor.position)
    } else {
        None
    };
    let direction = if read.latest { "DESC" } else { "ASC" };
    let mut stmt = db
        .prepare(&format!(
            "SELECT id,role,content,timestamp,author FROM api_messages
        WHERE scope=? AND session_id=? AND (?3 IS NULL OR id<?3) AND (?4 IS NULL OR id=?4)
        ORDER BY id {direction} LIMIT ?5 OFFSET ?6"
        ))
        .stored()?;
    let mut rows = stmt
        .query_map(
            params![scope, id, before, requested, limit + 1, read.offset],
            |r| wire_message(r, id),
        )
        .stored()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .stored()?;
    if requested.is_some() {
        return Ok(
            json!({"object":"amateras.message","session_id":id,"data":rows.pop().ok_or(missing)?}),
        );
    }
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let mut page = json!({"limit":limit,"offset":read.offset,"order":if read.latest{"latest"}else{"oldest"},"returned":rows.len()});
    if read.latest {
        rows.reverse();
        page["has_more"] = more.into();
        page["next_cursor"] = Value::Null;
        if let Some(pos) = rows.first().filter(|_| more).and_then(|r| r["id"].as_i64()) {
            page["next_cursor"] = TranscriptCursor::for_lineage(pos, MessageId(pos), read.view, id)
                .and_then(|c| c.encode())
                .map_err(|_| invalid)?
                .into();
        }
    }
    Ok(json!({"object":"list","data":rows,"session_id":id,"pagination":page}))
}

impl Store {
    pub(super) fn session_request(
        &self,
        method: &str,
        url: &str,
        body: &Value,
    ) -> Api<(u16, Value)> {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        let query = parse_query(query)?;
        let scope = &self.scope;
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction().stored()?;
        let unsupported = (405, "method_not_allowed");
        if method == "GET" && path == "/api/sessions/empty/count" {
            history_args(url)?;
            return Ok((200, empty_count(&tx, scope)?));
        }
        // A session named "stats" keeps its original resource URL.
        if method=="GET"&&path=="/api/sessions/stats"&&(query["view"]=="stats"||
            !tx.query_row("SELECT EXISTS(SELECT 1 FROM api_sessions WHERE scope=? AND id='stats' AND doc IS NOT NULL)",[scope],|r|r.get::<_,bool>(0)).stored()?){
            history_args(url)?;
            return Ok((200,history_stats(&tx,scope)?))
        }
        let (code, doc) = if path == "/api/sessions" {
            match method {
                "GET" => return Ok((200, list(&tx, scope, &query)?)),
                "POST" => (201, create(&tx, scope, body, None)?),
                _ => return Err(unsupported),
            }
        } else {
            let mut parts = path
                .strip_prefix("/api/sessions/")
                .ok_or(MISSING)?
                .split('/');
            let id = decode_component(parts.next().ok_or(INVALID_ID)?, false)?;
            check_id(&id)?;
            let doc = live_doc(&tx, scope, &id)?;
            let rest = parts.collect::<Vec<_>>();
            if matches!(method,"DELETE"|"PATCH"|"POST") && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM run_idempotency WHERE scope=? AND active=1 AND json_extract(status_json,'$.session_id')=?)",params![scope,id],|r|r.get::<_,bool>(0)).stored()?{
                return Err((409,"session_busy"));
            }
            match (method, rest.as_slice()) {
                ("GET", []) => (200, doc),
                ("PATCH", []) => (200, patch(&tx, scope, &id, doc, body)?),
                ("POST", ["model"]) => {
                    let settings = lock_options(body)?;
                    let reply = persist_model(&tx, scope, &id, &settings)?;
                    tx.commit().stored()?;
                    return Ok((200, reply));
                }
                ("POST", ["fork"]) => (201, create(&tx, scope, body, Some(doc))?),
                ("GET", ["messages"]) => {
                    return Ok((200, messages(&tx, scope, &id, &query, None)?))
                }
                ("GET", ["timeline"]) => {
                    return Ok((200, prompt_index(&tx, scope, &id, &history_args(url)?)?))
                }
                ("GET", ["messages", "around"]) => {
                    return Ok((200, around_prompt(&tx, scope, &id, &history_args(url)?)?))
                }
                ("GET", ["latest-descendant"]) => {
                    history_args(url)?;
                    // Local API forks are separate conversations.
                    return Ok((
                        200,
                        json!({"requested_session_id":id,"session_id":id,"path":[id],"changed":false}),
                    ));
                }
                ("GET", ["export"]) => {
                    history_args(url)?;
                    return Ok((200, export_history(&tx, scope, &id, doc)?));
                }
                ("GET", ["messages", mid]) => {
                    return Ok((200, messages(&tx, scope, &id, &json!({}), Some(mid))?))
                }
                ("DELETE", []) => {
                    tx.execute("DELETE FROM stored_responses WHERE scope=?1 AND id IN
                        (SELECT response_id FROM api_session_responses WHERE scope=?1 AND session_id=?2)",
                        params![scope,id]).stored()?;
                    tx.execute(
                        "DELETE FROM api_session_models WHERE scope=? AND session_id=?",
                        params![scope, id],
                    )
                    .stored()?;
                    tx.execute("DELETE FROM run_idempotency WHERE scope=? AND active=0 AND CASE WHEN json_valid(status_json) THEN json_extract(status_json,'$.session_id')=? END",params![scope,id]).stored()?;
                    tx.execute(
                        "DELETE FROM api_messages WHERE scope=? AND session_id=?",
                        params![scope, id],
                    )
                    .stored()?;
                    tx.execute(
                        "UPDATE api_sessions SET doc=NULL,prompt=NULL WHERE scope=? AND id=?",
                        params![scope, id],
                    )
                    .stored()?;
                    tx.commit().stored()?;
                    return Ok((
                        200,
                        json!({"object":"hermes.session.deleted","id":id,"deleted":true}),
                    ));
                }
                (_, []) => return Err(unsupported),
                _ => return Err((404, "not_found")),
            }
        };
        tx.commit().stored()?;
        Ok((code, json!({"object":"hermes.session","session":doc})))
    }
}

// Only fully settled pairs enter the transcript. A failed write rolls back
// both messages and the run receipt, so retries cannot observe half a turn.
pub(super) fn commit_chat(
    db: &Connection,
    scope: &str,
    state: &Value,
    input: &Value,
    author: Option<&Value>,
) -> rusqlite::Result<()> {
    let Some(id) = state["session_id"].as_str() else {
        return Ok(());
    };
    if state["status"] != "completed" {
        return Ok(());
    }
    let invalid = rusqlite::Error::InvalidQuery;
    let mut doc = live_doc(db, scope, id).map_err(|_| invalid)?;
    let answer = state["output"]
        .as_str()
        .ok_or(rusqlite::Error::InvalidQuery)?;
    for (role, text, key) in [
        (
            "user",
            match input {
                Value::String(s) => rusqlite::types::Value::Text(s.clone()),
                Value::Array(_) => rusqlite::types::Value::Blob(
                    serde_json::to_vec(input).map_err(|_| rusqlite::Error::InvalidQuery)?,
                ),
                _ => return Err(rusqlite::Error::InvalidQuery),
            },
            "created_at",
        ),
        (
            "assistant",
            rusqlite::types::Value::Text(answer.to_owned()),
            "updated_at",
        ),
    ] {
        db.execute(
            "INSERT INTO api_messages(scope,session_id,role,content,timestamp,author) VALUES(?,?,?,?,?,?)",
            params![scope,id,role,text,state[key].as_f64(),author.filter(|_|role=="user").map(Value::to_string)],
        )?;
    }
    doc["last_active"] = state["updated_at"].clone();
    doc["preview"] = answer.chars().take(200).collect::<String>().into();
    doc["end_reason"] = Value::Null;
    doc["ended_at"] = Value::Null;
    doc["unread"] = false.into();
    for key in [
        "message_count",
        "api_call_count",
        "tool_call_count",
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
    ] {
        let increment = if key == "message_count" {
            2
        } else {
            state["usage"][key].as_u64().unwrap_or(0)
        };
        doc[key] = doc[key]
            .as_u64()
            .unwrap_or(0)
            .saturating_add(increment)
            .into();
    }
    save_doc(db, scope, id, &doc).map_err(|_| rusqlite::Error::InvalidQuery)
}
pub(super) fn chat_id(encoded: &str) -> Api<String> {
    let id = decode_component(encoded, false)?;
    check_id(&id)?;
    Ok(id)
}
impl Store {
    pub(super) fn chat_history(&self, id: &str, instructions: &[Value]) -> Api<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let doc = live_doc(&db, &self.scope, id)?;
        if doc["archived"] == true {
            return Err((409, "session_archived"));
        }
        let mut rows = instructions.to_vec();
        if rows.is_empty() {
            let prompt: Option<String> = db
                .query_row(
                    "SELECT prompt FROM api_sessions WHERE scope=? AND id=?",
                    params![self.scope, id],
                    |r| r.get(0),
                )
                .stored()?;
            if let Some(s) = prompt.filter(|s| !s.trim().is_empty()) {
                rows.push(json!({"role":"system","content":s}));
            }
        }
        let mut stmt=db.prepare("SELECT role,content FROM api_messages WHERE scope=? AND session_id=? ORDER BY id DESC LIMIT 4097").stored()?;
        let start = rows.len();
        let mut bytes = 0usize;
        for row in stmt
            .query_map(params![self.scope, id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    stored_content(r, 1)?,
                    r.get_ref(1)?
                        .as_bytes()
                        .map_err(|_| rusqlite::Error::InvalidQuery)?
                        .len(),
                ))
            })
            .stored()?
        {
            let (role, text, size) = row.stored()?;
            bytes = bytes.saturating_add(size);
            if rows.len() >= 4096 || bytes > 4 * 1024 * 1024 {
                return Err((413, "history_too_large"));
            }
            rows.push(json!({"role":role,"content":text}));
        }
        rows[start..].reverse();
        if serde_json::to_vec(&rows).map_err(|_| UNAVAILABLE)?.len() > 4 * 1024 * 1024 {
            return Err((413, "history_too_large"));
        }
        Ok(rows)
    }
}

// Persist only normalized local generation settings. A caller cannot change
// the process provider or install endpoints and credentials through a lock.
pub(super) fn lock_options(body: &Value) -> Api<Value> {
    let model = super::api_server_openai_routes::LOCAL_MODEL;
    let fields = body.as_object().ok_or((400, "invalid_model_lock"))?;
    if fields.keys().any(|key| {
        !matches!(
            key.as_str(),
            "model" | "provider" | "model_options" | "require_model_lock"
        )
    }) {
        return Err((400, "unsupported_model_field"));
    }
    if body.get("require_model_lock").is_some_and(|v| v != true) {
        return Err((400, "invalid_model_lock"));
    }
    let requested = body["model"].as_str().unwrap_or_default().trim();
    let provider = match fields.get("provider") {
        None => "",
        Some(v) => v.as_str().ok_or((400, "invalid_provider"))?.trim(),
    };
    if requested.is_empty() && provider.is_empty() {
        return Err((400, "missing_model"));
    }
    if (!requested.is_empty() && requested != model) || !matches!(provider, "" | "stdio") {
        return Err((409, "model_lock_unavailable"));
    }
    if fields.contains_key("model") && !body["model"].is_string() {
        return Err((400, "invalid_model"));
    }
    super::api_server_request_options::local_turn_options(body)
        .map_err(|_| (400, "invalid_model_options"))
}
pub(super) fn persist_model(db: &Connection, scope: &str, id: &str, options: &Value) -> Api<Value> {
    let model = super::api_server_openai_routes::LOCAL_MODEL;
    let mut doc = live_doc(db, scope, id)?;
    db.execute(
        "INSERT INTO api_session_models(scope,session_id,options) VALUES(?,?,?)
         ON CONFLICT(scope,session_id) DO UPDATE SET options=excluded.options",
        params![scope, id, options.to_string()],
    )
    .stored()?;
    doc["model"] = model.into();
    doc["has_model_config"] = true.into();
    save_doc(db, scope, id, &doc)?;
    Ok(json!({"object":"hermes.session.model_lock","session_id":id,
        "runtime":{"model":model,"provider":"stdio","model_lock":"accepted","route_source":"raw_request"}}))
}

impl Store {
    pub(super) fn session_options(&self, id: &str, overrides: &Value) -> Api<Option<Value>> {
        let db = self.db.lock().unwrap();
        let stored: Option<String> = db
            .query_row(
                "SELECT options FROM api_session_models WHERE scope=? AND session_id=?",
                params![self.scope, id],
                |r| r.get(0),
            )
            .optional()
            .stored()?;
        let Some(raw) = stored else { return Ok(None) };
        let mut options: Value = serde_json::from_str(&raw).map_err(|_| UNAVAILABLE)?;
        if !options.is_null() && !options.is_object() {
            return Err(UNAVAILABLE);
        }
        if let Some(map) = overrides.as_object() {
            for (key, v) in map {
                options[key] = v.clone();
            }
        }
        Ok(Some(options))
    }
}

impl Store {
    pub(super) fn analytics(&self, days: u16, models: bool) -> Api<Value> {
        use crate::persistence::sqlite::conversation::usage_analytics::SQLiteUsageAnalytics;
        let data = {
            let db = self.db.lock().unwrap();
            let tx = db.unchecked_transaction().stored()?;
            let data = SQLiteUsageAnalytics::new(&tx)
                .gateway_usage(&self.scope, now() - f64::from(days) * 86400., models)
                .stored()?;
            tx.commit().stored()?;
            data
        };
        Ok(crate::hermes_cli::web_routers::analytics::report(
            data, days, models,
        ))
    }
}

use crate::hermes_cli::web_routers::sessions::{search_result, SearchQuery};

fn searchable_text(raw: rusqlite::types::ValueRef<'_>) -> Option<String> {
    match raw {
        rusqlite::types::ValueRef::Text(bytes) => {
            std::str::from_utf8(bytes).ok().map(str::to_owned)
        }
        rusqlite::types::ValueRef::Blob(bytes) => {
            let parts: Vec<Value> = serde_json::from_slice(bytes).ok()?;
            Some(
                parts
                    .iter()
                    .filter_map(|part| {
                        part.as_str().or_else(|| {
                            matches!(part["type"].as_str(), Some("input_text" | "text"))
                                .then(|| part["text"].as_str())
                                .flatten()
                        })
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        }
        _ => None,
    }
}
fn excerpt(text: &str, terms: &[String]) -> Option<String> {
    let first = terms.first()?;
    let lower = text.to_lowercase();
    let at = lower.find(first)?;
    if !terms[1..].iter().all(|term| lower.contains(term)) {
        return None;
    }
    let start = lower[..at].chars().count().saturating_sub(60);
    let sample: String = text.chars().skip(start).take(240).collect();
    Some(if start > 0 {
        format!("…{sample}")
    } else {
        sample
    })
}
impl Store {
    pub(super) fn search_sessions(&self, q: &SearchQuery) -> Api<Value> {
        let mut hits = vec![];
        if q.text.is_empty() {
            return Ok(json!({"results":hits}));
        }
        let db = self.db.lock().unwrap();
        let tx = db.unchecked_transaction().stored()?;
        let stamp = now();
        let mut seen = std::collections::HashSet::new();
        let terms: Vec<_> = q
            .words()
            .iter()
            .map(|w| w.trim_matches('"').trim_end_matches('*').to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        // Unlike the profile store, the API store contains independent
        // sessions and forks only. A fork is never a compression edge.
        for stage in ["id", "content", "title"] {
            if hits.len() >= q.limit {
                break;
            }
            let sql=match stage{
                "id"=>"SELECT id,doc,NULL,NULL FROM api_sessions WHERE scope=?1 AND doc IS NOT NULL
                  AND instr(lower(id),lower(?2))>0 ORDER BY id=?2 DESC,json_extract(doc,'$.last_active') DESC,id",
                "content" if terms.is_empty()=>continue,
                "content"=>"SELECT s.id,s.doc,m.role,m.content FROM api_messages m
                  JOIN api_sessions s ON s.scope=m.scope AND s.id=m.session_id
                  WHERE m.scope=?1 AND s.doc IS NOT NULL AND m.role IN ('user','assistant')
                  ORDER BY m.id DESC",
                _=>"SELECT id,doc,NULL,NULL FROM api_sessions WHERE scope=?1 AND doc IS NOT NULL
                  AND instr(lower(json_extract(doc,'$.title')),lower(?2))>0
                  ORDER BY json_extract(doc,'$.last_active') DESC,id"
            };
            let mut stmt = tx.prepare(sql).stored()?;
            let mut rows = if stage == "content" {
                stmt.query([&self.scope])
            } else {
                stmt.query(params![self.scope, q.text])
            }
            .stored()?;
            while let Some(row) = rows.next().stored()? {
                let id: String = row.get(0).stored()?;
                if seen.contains(&id) {
                    continue;
                }
                let doc = session_value(row.get(1).stored()?)?;
                if doc["hidden"] == true || !q.allows(doc["source"].as_str().unwrap_or_default()) {
                    continue;
                }
                let role: Option<String> = row.get(2).stored()?;
                let snippet = if role.is_some() {
                    let Some(hit) =
                        searchable_text(row.get_ref(3).stored()?).and_then(|s| excerpt(&s, &terms))
                    else {
                        continue;
                    };
                    hit
                } else if let Some(preview) = doc["preview"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    preview.into()
                } else if stage == "id" {
                    format!("Session ID: {id}")
                } else {
                    format!("Session title matched: {}", q.text)
                };
                hits.push(search_result(
                    &doc,
                    &id,
                    "default",
                    stamp,
                    &snippet,
                    role.as_deref(),
                ));
                seen.insert(id);
                if hits.len() >= q.limit {
                    break;
                }
            }
        }
        tx.commit().stored()?;
        Ok(json!({"results":hits}))
    }
}

use crate::persistence::sqlite::conversation::_store::timeline;

fn wire_message(r: &rusqlite::Row<'_>, id: &str) -> rusqlite::Result<Value> {
    let mut row = json!({"id":r.get::<_,i64>(0)?,"session_id":id,"role":r.get::<_,String>(1)?,
        "content":stored_content(r,2)?,"timestamp":r.get::<_,f64>(3)?});
    if let Some(label) = r.get::<_, Option<String>>(4)? {
        if let Some(author) = crate::agent::turn_author::parse_turn_author(&Value::String(label)) {
            row["author"] = author;
        }
    }
    Ok(row)
}
fn history_args(url: &str) -> Api<Value> {
    use crate::hermes_cli::{
        web_deps::Invocation, web_server, web_server_profiles::serving_profile_name,
    };
    let invalid = |code| (code, "invalid_history_query");
    let request = web_server::resolve("GET", url, "").map_err(invalid)?;
    let args = Invocation {
        request: &request,
        principal: None,
        json: None,
        raw: &[],
        content_type: None,
    }
    .arguments()
    .map_err(invalid)?;
    if serving_profile_name(args["profile"].as_str(), "default") != "default" {
        return Err((403, "invalid_profile"));
    }
    Ok(args)
}

fn history_stats(db: &Connection, scope: &str) -> Api<Value> {
    let mut stmt=db.prepare("SELECT json_extract(doc,'$.source'),json_extract(doc,'$.archived'),count(*)
        FROM api_sessions WHERE scope=? AND doc IS NOT NULL AND coalesce(json_extract(doc,'$.hidden'),0)=0
        GROUP BY 1,2").stored()?;
    let mut rows = stmt.query([scope]).stored()?;
    let (mut total, mut archived) = (0i64, 0i64);
    let mut sources = std::collections::BTreeMap::new();
    while let Some(row) = rows.next().stored()? {
        let source: String = row.get(0).stored()?;
        let n: i64 = row.get(2).stored()?;
        total += n;
        *sources.entry(source).or_insert(0i64) += n;
        if row.get::<_, bool>(1).stored()? {
            archived += n
        }
    }
    let count:i64=db.query_row("SELECT count(*) FROM api_messages m JOIN api_sessions s
        ON s.scope=m.scope AND s.id=m.session_id WHERE m.scope=? AND s.doc IS NOT NULL AND coalesce(json_extract(s.doc,'$.hidden'),0)=0",
        [scope],|r|r.get(0)).stored()?;
    Ok(
        json!({"total":total,"archived":archived,"active_store":total-archived,"by_source":sources,"messages":count}),
    )
}
fn empty_count(db: &Connection, scope: &str) -> Api<Value> {
    let n: i64 = db
        .query_row(
            "SELECT count(*) FROM api_sessions s WHERE scope=? AND doc IS NOT NULL
        AND json_extract(doc,'$.ended_at') IS NOT NULL AND json_extract(doc,'$.archived')=0
        AND json_extract(doc,'$.hidden')=0 AND json_extract(doc,'$.pinned')=0
        AND json_extract(doc,'$.message_count')=0 AND NOT EXISTS(
            SELECT 1 FROM api_messages WHERE scope=s.scope AND session_id=s.id)",
            [scope],
            |r| r.get(0),
        )
        .stored()?;
    Ok(json!({"count":n}))
}

// Only retain the requested prompt previews; skipped messages and image
// attachments do not accumulate in memory while computing the total.
fn prompt_index(db: &Connection, scope: &str, id: &str, args: &Value) -> Api<Value> {
    let limit = args["limit"].as_u64().unwrap_or(500) as usize;
    let after = args["after_row_id"].as_i64().unwrap_or_default();
    let mut stmt = db
        .prepare(
            "SELECT id,role,content,timestamp,author FROM api_messages
        WHERE scope=? AND session_id=? AND role='user' ORDER BY id",
        )
        .stored()?;
    let mut rows = stmt.query(params![scope, id]).stored()?;
    let mut entries = vec![];
    let mut total = 0usize;
    let mut start = 0usize;
    while let Some(row) = rows.next().stored()? {
        let message = wire_message(row, id).stored()?;
        let Some(text) = timeline::prompt_text(&message) else {
            continue;
        };
        total += 1;
        if message["id"] == after {
            entries.clear();
            start = total;
        } else if entries.len() < limit {
            entries.push(json!({"row_id":message["id"],"timestamp":message["timestamp"],"preview":timeline::preview(&text)}));
        }
    }
    let more = start + entries.len() < total;
    let next = entries.last().filter(|_| more).map(|v| &v["row_id"]);
    Ok(
        json!({"session_id":id,"profile":"default","entries":entries,"pagination":{
        "limit":limit,"after_row_id":after,"returned":entries.len(),"total":total,"has_more":more,"next_cursor":next}}),
    )
}
fn around_prompt(db: &Connection, scope: &str, id: &str, args: &Value) -> Api<Value> {
    let limit = args["limit"].as_i64().unwrap_or(120);
    let anchor = args["row_id"].as_i64().ok_or((422, "missing_row_id"))?;
    let absent = (404, "prompt_not_found");
    let mut stmt = db
        .prepare(
            "SELECT id,role,content,timestamp,author FROM api_messages
        WHERE scope=? AND session_id=? AND id>=? ORDER BY id LIMIT ?",
        )
        .stored()?;
    let mut rows = stmt.query(params![scope, id, anchor, limit]).stored()?;
    let first = wire_message(rows.next().stored()?.ok_or(absent)?, id).stored()?;
    if first["id"] != anchor || timeline::prompt_text(&first).is_none() {
        return Err(absent);
    }
    let mut page = vec![first];
    while let Some(row) = rows.next().stored()? {
        page.push(wire_message(row, id).stored()?)
    }
    let (offset, total): (i64, i64) = db
        .query_row(
            "SELECT count(*) FILTER(WHERE id<?),count(*) FROM api_messages
        WHERE scope=? AND session_id=?",
            params![anchor, scope, id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .stored()?;
    Ok(
        json!({"session_id":id,"profile":"default","messages":page,"pagination":{
        "row_id":anchor,"limit":limit,"returned":page.len(),"order":"oldest","offset":offset,"total":total,
        "has_older":offset>0,"has_newer":offset+(page.len() as i64)<total}}),
    )
}
fn export_history(db: &Connection, scope: &str, id: &str, mut doc: Value) -> Api<Value> {
    let mut stmt=db.prepare("SELECT id,role,content,timestamp,author FROM api_messages WHERE scope=? AND session_id=? ORDER BY id").stored()?;
    let mut rows = stmt.query(params![scope, id]).stored()?;
    let mut data = vec![];
    let mut budget = 16usize * 1024 * 1024;
    while let Some(row) = rows.next().stored()? {
        let message = wire_message(row, id).stored()?;
        budget = budget
            .checked_sub(message.to_string().len())
            .ok_or((413, "session_export_too_large"))?;
        data.push(message)
    }
    doc["profile"] = "default".into();
    doc["messages"] = data.into();
    Ok(doc)
}
