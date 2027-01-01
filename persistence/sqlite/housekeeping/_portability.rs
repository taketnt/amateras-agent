//! Logical, profile-bound transcript transfer. No runtime authority is restored from a payload.
use crate::{
    persistence::{
        core::{
            conventions::RowVisibility,
            errors::PersistenceError,
            identity::{MessageId, SessionId},
        },
        housekeeping::maintenance::*,
        sqlite::{
            authority::_runtime::{epoch, refuse, sql_error as sql},
            conversation::_store::{
                messages_sql::{parse_tool_calls, tool_calls_count},
                portability::session_last_active,
                retirement::retired_in,
                rules::coerce_epoch,
                sessions::get_session,
                sql_common::{ensure_store_schema, resume_lineage_ids},
                worker_lifecycle::insert_session_row_in_transaction,
            },
        },
    },
    session_rules::{activity::session_is_active, session_ids::new_session_id},
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{SystemTime, UNIX_EPOCH},
};

pub struct ImportScope<'a> {
    pub profile: &'a str,
    /// Required when this database has a runtime epoch.
    pub epoch: Option<u64>,
    pub active_projects: &'a BTreeSet<String>,
}
fn bad(s: &str) -> PersistenceError {
    PersistenceError::PermanentStoreError(s.to_owned())
}
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite())
}
fn integer(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_bool().map(i64::from))
        .or_else(|| v.as_str()?.trim().parse().ok())
}
fn flag(v: &Value, default: bool) -> bool {
    integer(v).map_or(default, |i| i != 0)
}
fn text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        _ => Some(v.to_string()),
    }
}
fn export_one(
    db: &Connection,
    id: &str,
    include_compacted: bool,
    include_inactive: bool,
) -> MaintenanceResult<Option<SessionExport>> {
    let Some(mut v) = get_session(db, id).map_err(sql)? else {
        return Ok(None);
    };
    let recency = session_last_active(db, id).map_err(sql)?;
    if !session_is_active(&v["ended_at"], &json!(recency), now()) {
        v["turn_started_at"] = Value::Null;
    }
    let mut stmt = db
        .prepare("SELECT rowid,body FROM messages WHERE session_id=? ORDER BY seq")
        .map_err(sql)?;
    let mut rows = stmt.query([id]).map_err(sql)?;
    let (mut live, mut calls) = (0i64, 0i64);
    let mut messages = Vec::new();
    while let Some(row) = rows.next().map_err(sql)? {
        let rowid = row.get::<_, i64>(0).map_err(sql)?;
        let v: Value = serde_json::from_str(&row.get::<_, String>(1).map_err(sql)?)
            .map_err(|_| bad("invalid message JSON"))?;
        let active = flag(&v["active"], true);
        let compacted = flag(&v["compacted"], false);
        if active {
            live += 1;
            calls += tool_calls_count(&parse_tool_calls(&v["tool_calls"])) as i64;
        } else if !(include_inactive || (include_compacted && compacted)) {
            continue;
        }
        messages.push(ExportedMessage {
            id: MessageId(rowid),
            session_id: SessionId(id.to_owned()),
            role: text(&v["role"]).ok_or_else(|| bad("missing role"))?,
            content: v["content"].clone(),
            timestamp: coerce_epoch(&v["timestamp"]).unwrap_or_default(),
            visibility: if active {
                RowVisibility::Active
            } else if compacted {
                RowVisibility::CompactionArchived
            } else {
                RowVisibility::Rewound
            },
            tool_call_id: text(&v["tool_call_id"]),
            tool_calls: (!v["tool_calls"].is_null()).then(|| parse_tool_calls(&v["tool_calls"])),
            tool_name: text(&v["tool_name"]),
            effect_disposition: text(&v["effect_disposition"]),
            token_count: integer(&v["token_count"]),
            finish_reason: text(&v["finish_reason"]),
            reasoning: text(&v["reasoning"]),
            reasoning_content: text(&v["reasoning_content"]),
            reasoning_details: text(&v["reasoning_details"]),
            codex_reasoning_items: text(&v["codex_reasoning_items"]),
            codex_message_items: text(&v["codex_message_items"]),
            platform_message_id: text(&v["platform_message_id"]),
            observed: flag(&v["observed"], false),
            compressed_summary: flag(&v["compressed_summary"], false),
            api_content: text(&v["api_content"]),
            display_kind: text(&v["display_kind"]),
            display_metadata: v["display_metadata"]
                .as_object()
                .map(|m| m.clone().into_iter().collect()),
            message_uid: text(&v["message_uid"]),
            absorbed_message_uids: text(&v["absorbed_message_uids"]),
            tool_call_uids: text(&v["tool_call_uids"]),
            tool_call_uid: text(&v["tool_call_uid"]),
            content_truncated: flag(&v["content_truncated"], false),
            content_bytes: integer(&v["content_bytes"]),
            content_chars: integer(&v["content_chars"]),
        });
    }
    let session = SessionExportRow {
        id: SessionId(id.to_owned()),
        runtime_revision: integer(&v["runtime_revision"]).unwrap_or_default(),
        runtime_generation: integer(&v["runtime_generation"]).unwrap_or_default(),
        source: text(&v["source"]).unwrap_or_default(),
        created_source: text(&v["created_source"]),
        user_id: text(&v["user_id"]),
        session_key: text(&v["session_key"]),
        chat_id: text(&v["chat_id"]),
        chat_type: text(&v["chat_type"]),
        thread_id: text(&v["thread_id"]),
        display_name: text(&v["display_name"]),
        origin_json: text(&v["origin_json"]),
        expiry_finalized: integer(&v["expiry_finalized"]).unwrap_or_default(),
        model: text(&v["model"]),
        model_config: text(&v["model_config"]),
        system_prompt: text(&v["system_prompt"]),
        system_prompt_hash: text(&v["system_prompt_hash"]),
        parent_session_id: text(&v["parent_session_id"]).map(SessionId),
        started_at: number(&v["started_at"]).unwrap_or_default(),
        ended_at: number(&v["ended_at"]),
        end_reason: text(&v["end_reason"]),
        message_count: live,
        tool_call_count: calls,
        input_tokens: integer(&v["input_tokens"]).unwrap_or_default(),
        output_tokens: integer(&v["output_tokens"]).unwrap_or_default(),
        cache_read_tokens: integer(&v["cache_read_tokens"]).unwrap_or_default(),
        cache_write_tokens: integer(&v["cache_write_tokens"]).unwrap_or_default(),
        reasoning_tokens: integer(&v["reasoning_tokens"]).unwrap_or_default(),
        cwd: text(&v["cwd"]),
        git_branch: text(&v["git_branch"]),
        git_repo_root: text(&v["git_repo_root"]),
        git_metadata_generation: integer(&v["git_metadata_generation"]).unwrap_or_default(),
        billing_provider: text(&v["billing_provider"]),
        billing_base_url: text(&v["billing_base_url"]),
        billing_mode: text(&v["billing_mode"]),
        estimated_cost_usd: number(&v["estimated_cost_usd"]),
        actual_cost_usd: number(&v["actual_cost_usd"]),
        cost_status: text(&v["cost_status"]),
        cost_source: text(&v["cost_source"]),
        pricing_version: text(&v["pricing_version"]),
        title: text(&v["title"]),
        title_source: text(&v["title_source"]),
        last_activity_at: number(&v["last_activity_at"]),
        last_activity_description: text(&v["last_activity_description"]),
        last_activity_provenance: text(&v["last_activity_provenance"]),
        turn_started_at: number(&v["turn_started_at"]),
        api_call_count: integer(&v["api_call_count"]).unwrap_or_default(),
        handoff_state: text(&v["handoff_state"]),
        handoff_platform: text(&v["handoff_platform"]),
        handoff_error: text(&v["handoff_error"]),
        compression_failure_cooldown_until: number(&v["compression_failure_cooldown_until"]),
        compression_failure_error: text(&v["compression_failure_error"]),
        compression_fallback_streak: integer(&v["compression_fallback_streak"]).unwrap_or_default(),
        compression_ineffective_count: integer(&v["compression_ineffective_count"])
            .unwrap_or_default(),
        compression_recovery_deadline: number(&v["compression_recovery_deadline"]),
        compression_overload_streak: integer(&v["compression_overload_streak"]).unwrap_or_default(),
        profile_name: text(&v["profile_name"]),
        transport_profile: text(&v["transport_profile"]),
        rewind_count: integer(&v["rewind_count"]).unwrap_or_default(),
        archived: integer(&v["archived"]).unwrap_or_default(),
        auto_archived: integer(&v["auto_archived"]).unwrap_or_default(),
        pinned: integer(&v["pinned"]).unwrap_or_default(),
        hidden: integer(&v["hidden"]).unwrap_or_default(),
        last_read_at: number(&v["last_read_at"]),
        tool_names: text(&v["tool_names"]),
        transcript_revision: integer(&v["transcript_revision"]).unwrap_or_default(),
        prompt_cache_clock: text(&v["prompt_cache_clock"]),
        project_id: text(&v["project_id"]),
        last_active: recency,
        reset_from: text(&v["reset_from"]).map(SessionId),
        branched_from: text(&v["branched_from"]).map(SessionId),
    };
    Ok(Some(SessionExport { session, messages }))
}

pub fn export_session(
    db: &Connection,
    id: &SessionId,
    include_compacted: bool,
    include_inactive: bool,
) -> MaintenanceResult<Option<SessionExport>> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    export_one(&tx, &id.0, include_compacted, include_inactive)
}
pub fn export_session_lineage(
    db: &Connection,
    id: &SessionId,
    include_compacted: bool,
    include_inactive: bool,
) -> MaintenanceResult<Option<SessionLineageExport>> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    let mut segments = Vec::new();
    for sid in resume_lineage_ids(&tx, &id.0).map_err(sql)? {
        if let Some(seg) = export_one(&tx, &sid, include_compacted, include_inactive)? {
            segments.push(seg);
        }
    }
    if segments.is_empty() {
        return Ok(None);
    }
    let lineage_session_ids = segments.iter().map(|s| s.session.id.clone()).collect();
    let messages: Vec<_> = segments
        .iter()
        .flat_map(|s| s.messages.iter().cloned())
        .collect();
    Ok(Some(SessionLineageExport {
        segments,
        lineage_session_ids,
        message_count: messages.len() as i64,
        messages,
    }))
}
pub fn export_all(
    db: &Connection,
    source: Option<&str>,
    include_compacted: bool,
    include_inactive: bool,
) -> MaintenanceResult<Vec<SessionExport>> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    let mut stmt=tx.prepare("SELECT id FROM sessions WHERE ?1 IS NULL OR source=?1 ORDER BY started_at DESC,id LIMIT 100000").map_err(sql)?;
    let mut out = Vec::new();
    for id in stmt
        .query_map([source], |r| r.get::<_, String>(0))
        .map_err(sql)?
    {
        if let Some(item) = export_one(&tx, &id.map_err(sql)?, include_compacted, include_inactive)?
        {
            out.push(item);
        }
    }
    Ok(out)
}

const COUNTERS: &[&str] = &[
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "api_call_count",
];
const EXTRA: &[(&str, &str)] = &[
    ("auto_archived", "INTEGER DEFAULT 0"),
    ("estimated_cost_usd", "REAL"),
    ("actual_cost_usd", "REAL"),
    ("project_id", "TEXT"),
    ("billing_provider", "TEXT"),
    ("billing_base_url", "TEXT"),
    ("billing_mode", "TEXT"),
    ("cost_status", "TEXT"),
    ("cost_source", "TEXT"),
    ("pricing_version", "TEXT"),
];
fn validate(
    raw: &Row,
    seen: &BTreeSet<String>,
    bytes: &mut usize,
    count: &mut usize,
) -> Result<Value, String> {
    let id = raw.get("id").and_then(Value::as_str).unwrap_or("").trim();
    if id.is_empty() || id.chars().any(char::is_control) {
        return Err("invalid session id".into());
    }
    if seen.contains(id) {
        return Err("duplicate session id".into());
    }
    let mut data = raw.clone();
    data.remove("timings");
    let size = serde_json::to_vec(&data)
        .map_err(|_| "invalid session JSON")?
        .len();
    *bytes = bytes.saturating_add(size);
    if size > IMPORT_MAX_SESSION_BYTES || *bytes > IMPORT_MAX_TOTAL_BYTES {
        return Err("import size limit exceeded".into());
    }
    let mut v = Value::Object(data);
    v["id"] = json!(id);
    for field in [
        "parent_session_id",
        "source",
        "user_id",
        "model",
        "system_prompt",
        "end_reason",
        "cwd",
        "git_branch",
        "git_repo_root",
        "billing_provider",
        "billing_base_url",
        "billing_mode",
        "cost_status",
        "cost_source",
        "pricing_version",
        "title",
        "project_id",
    ] {
        if !v[field].is_null() && !v[field].is_string() {
            return Err(format!("{field} must be a string"));
        }
    }
    if !v["started_at"].is_null() && coerce_epoch(&v["started_at"]).is_none() {
        return Err("invalid session timestamp".into());
    }
    if let Some(s) = v["model_config"].as_str() {
        v["model_config"] = serde_json::from_str(s).map_err(|_| "invalid model_config")?;
    }
    if !v["model_config"].is_null() && !v["model_config"].is_object() {
        return Err("model_config must be an object".into());
    }
    for &field in COUNTERS {
        if v[field].is_u64() && !v[field].is_i64() {
            return Err(format!("{field} outside SQLite integer range"));
        }
    }
    if v["messages"].is_null() {
        v["messages"] = json!([]);
    }
    let messages = v["messages"]
        .as_array_mut()
        .ok_or("messages must be an array")?;
    *count = count.saturating_add(messages.len());
    if messages.len() > IMPORT_MAX_MESSAGES_PER_SESSION || *count > IMPORT_MAX_TOTAL_MESSAGES {
        return Err("message limit exceeded".into());
    }
    for (i, m) in messages.iter_mut().enumerate() {
        if m["role"].as_str().is_none_or(str::is_empty) {
            return Err(format!("messages[{i}] missing role"));
        }
        for k in [
            "tool_call_id",
            "tool_name",
            "effect_disposition",
            "finish_reason",
            "reasoning",
            "reasoning_content",
            "platform_message_id",
            "message_id",
        ] {
            if !m[k].is_null() && !m[k].is_string() {
                return Err(format!("messages[{i}].{k} must be text"));
            }
        }
        if !m["token_count"].is_null() {
            m["token_count"] = json!(integer(&m["token_count"]).ok_or("invalid token_count")?);
        }
        if m["content"].is_u64() && !m["content"].is_i64() {
            return Err("content outside SQLite integer range".into());
        }
        if !m["timestamp"].is_null() {
            m["timestamp"] =
                json!(coerce_epoch(&m["timestamp"]).ok_or("invalid message timestamp")?);
        }
        sanitize_message(m);
    }
    Ok(v)
}
pub(crate) fn sanitize_message(m: &mut Value) {
    for k in [
        "reasoning_details",
        "codex_reasoning_items",
        "codex_message_items",
        "absorbed_message_uids",
        "tool_call_uids",
    ] {
        if let Some(decoded) = m[k]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
        {
            m[k] = decoded;
        }
    }
    if let Some(obj) = m.as_object_mut() {
        for k in [
            "id",
            "session_id",
            "seq",
            "_row_id",
            "runtime_generation",
            "runtime_revision",
            "profile_name",
            "owner",
            "claim_token",
        ] {
            obj.remove(k);
        }
    }
    let active = flag(&m["active"], true);
    m["active"] = json!(i64::from(active));
    m["compacted"] = json!(i64::from(!active && flag(&m["compacted"], false)));
}
fn begin<'a>(
    db: &'a mut Connection,
    scope: &ImportScope<'_>,
) -> MaintenanceResult<Transaction<'a>> {
    if scope.profile.trim().is_empty() {
        return Err(refuse("permission_denied"));
    }
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql)?;
    if let Some(e) = scope.epoch {
        epoch(&tx, e)?;
    } else if tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='runtime_epoch')",
            [],
            |r| r.get::<_, bool>(0),
        )
        .map_err(sql)?
        && tx
            .query_row("SELECT EXISTS(SELECT 1 FROM runtime_epoch)", [], |r| {
                r.get::<_, bool>(0)
            })
            .map_err(sql)?
    {
        return Err(refuse("stale_epoch"));
    }
    ensure_import_schema(&tx)?;
    Ok(tx)
}
pub(crate) fn ensure_import_schema(tx: &Transaction<'_>) -> MaintenanceResult<()> {
    ensure_store_schema(tx).map_err(sql)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS session_lifecycle(id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,metadata TEXT NOT NULL)").map_err(sql)?;
    for (col, ty) in EXTRA
        .iter()
        .copied()
        .chain(COUNTERS.iter().map(|k| (*k, "INTEGER DEFAULT 0")))
    {
        if !tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name=?)",
                [col],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sql)?
        {
            tx.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {col} {ty}"))
                .map_err(sql)?;
        }
    }
    Ok(())
}
pub(crate) fn insert(
    tx: &Transaction<'_>,
    v: &Value,
    scope: &ImportScope<'_>,
) -> MaintenanceResult<()> {
    let id = v["id"].as_str().ok_or_else(|| bad("missing id"))?;
    let source = v["source"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("import");
    let started = coerce_epoch(&v["started_at"]).unwrap_or_else(now);
    let fields = json!({"user_id":v["user_id"],"model":v["model"],"model_config":v["model_config"],"system_prompt":v["system_prompt"],"cwd":v["cwd"],"git_repo_root":v["git_repo_root"]});
    insert_session_row_in_transaction(tx, id, source, &fields, scope.profile, started)
        .map_err(sql)?;
    let project = v["project_id"]
        .as_str()
        .filter(|p| p.is_empty() || scope.active_projects.contains(*p));
    let archived = flag(&v["archived"], false);
    let messages = v["messages"]
        .as_array()
        .ok_or_else(|| bad("missing messages"))?;
    let ended = number(&v["ended_at"]);
    let mut recent = started;
    let mut stmt = tx
        .prepare("INSERT INTO messages(session_id,seq,body) VALUES(?,?,?)")
        .map_err(sql)?;
    for (seq, m) in messages.iter().enumerate() {
        if let Some(ts) = coerce_epoch(&m["timestamp"]) {
            recent = recent.max(ts);
        }
        stmt.execute(params![id, seq as i64, m.to_string()])
            .map_err(sql)?;
    }
    tx.execute("UPDATE sessions SET profile_name=?,project_id=?,row_count=?,archived=?,auto_archived=?,pinned=?,hidden=?,title=?,ended_at=?,end_reason=?,cwd=?,git_branch=?,git_repo_root=?,last_active=?,updated_at=?,phase=? WHERE id=?",
        params![scope.profile,project,messages.len() as i64,archived,archived && flag(&v["auto_archived"],false),flag(&v["pinned"],false),flag(&v["hidden"],false),v["title"].as_str(),ended,v["end_reason"].as_str(),v["cwd"].as_str(),v["git_branch"].as_str(),v["git_repo_root"].as_str(),recent,recent as i64,if ended.is_some(){"complete"}else{"new"},id]).map_err(sql)?;
    for &k in COUNTERS {
        tx.execute(
            &format!("UPDATE sessions SET {k}=? WHERE id=?"),
            params![integer(&v[k]).unwrap_or_default(), id],
        )
        .map_err(sql)?;
    }
    for &(k, t) in EXTRA {
        if k == "project_id" || k == "auto_archived" {
            continue;
        }
        let q = format!("UPDATE sessions SET {k}=? WHERE id=?");
        if t == "REAL" {
            tx.execute(&q, params![number(&v[k]), id]).map_err(sql)?;
        } else {
            tx.execute(&q, params![v[k].as_str(), id]).map_err(sql)?;
        }
    }
    Ok(())
}
pub(crate) fn can_attach(
    tx: &Connection,
    id: &str,
    parent: &str,
    links: &BTreeMap<String, String>,
    profile: &str,
) -> MaintenanceResult<bool> {
    let mut seen = BTreeSet::from([id.to_owned()]);
    let mut next = Some(parent.to_owned());
    while let Some(sid) = next {
        if !seen.insert(sid.clone()) {
            return Ok(false);
        }
        let Some((owner, ancestor)) = tx
            .query_row(
                "SELECT profile_name,parent_session_id FROM sessions WHERE id=?",
                [&sid],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                    ))
                },
            )
            .optional()
            .map_err(sql)?
        else {
            return Ok(false);
        };
        if owner
            .as_deref()
            .is_some_and(|s| !s.is_empty() && s != profile)
        {
            return Ok(false);
        }
        next = links.get(&sid).cloned().or(ancestor);
    }
    Ok(true)
}
pub fn import_sessions(
    db: &mut Connection,
    sessions: &[Row],
    scope: &ImportScope<'_>,
) -> MaintenanceResult<ImportResult> {
    if sessions.len() > IMPORT_MAX_SESSIONS {
        return Err(bad("too many sessions"));
    }
    let mut result = ImportResult::default();
    let (mut bytes, mut count) = (0usize, 0usize);
    let mut seen = BTreeSet::new();
    let mut normalized = Vec::new();
    for (index, row) in sessions.iter().enumerate() {
        match validate(row, &seen, &mut bytes, &mut count) {
            Err(e) => result
                .errors
                .push(json!({"index":index,"session_id":row.get("id"),"error":e})),
            Ok(v) => {
                seen.insert(v["id"].as_str().unwrap_or_default().to_owned());
                normalized.push(v);
            }
        }
    }
    if !result.errors.is_empty() {
        return Ok(result);
    }
    let tx = begin(db, scope)?;
    for id in seen {
        if retired_in(&tx, &id).map_err(sql)? {
            result.errors.push(json!(format!(
                "session {id} was deleted here; a deleted session is not restored"
            )));
        }
    }
    if !result.errors.is_empty() {
        return Ok(result);
    }
    let mut links = BTreeMap::new();
    for v in normalized {
        let id = v["id"].as_str().ok_or_else(|| bad("missing session id"))?;
        if let Some((owner, generation)) = tx
            .query_row(
                "SELECT profile_name,runtime_generation FROM sessions WHERE id=?",
                [id],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()
            .map_err(sql)?
        {
            if owner
                .as_deref()
                .is_some_and(|s| !s.is_empty() && s != scope.profile)
            {
                return Err(refuse("permission_denied"));
            }
            if !v["runtime_generation"].is_null() {
                let g =
                    integer(&v["runtime_generation"]).ok_or_else(|| refuse("stale_generation"))?;
                if g != generation {
                    return Err(refuse("stale_generation"));
                }
            }
            result.skipped_ids.push(SessionId(id.to_owned()));
            continue;
        }
        insert(&tx, &v, scope)?;
        if let Some(p) = v["parent_session_id"]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            links.insert(id.to_owned(), p.to_owned());
        }
        result.imported_ids.push(SessionId(id.to_owned()));
    }
    for id in &result.imported_ids {
        if let Some(parent) = links.get(&id.0) {
            if can_attach(&tx, &id.0, parent, &links, scope.profile)? {
                tx.execute(
                    "UPDATE sessions SET parent_session_id=? WHERE id=?",
                    params![parent, id.0],
                )
                .map_err(sql)?;
            } else {
                links.remove(&id.0);
                result.detached += 1;
            }
        }
    }
    tx.commit().map_err(sql)?;
    result.ok = true;
    result.imported = result.imported_ids.len() as i64;
    result.skipped = result.skipped_ids.len() as i64;
    Ok(result)
}

pub fn find_foreign_import(
    db: &Connection,
    origin: &ForeignOrigin,
) -> MaintenanceResult<Option<SessionId>> {
    let mut stmt=db.prepare("SELECT id,origin_json FROM sessions WHERE source=? AND origin_json IS NOT NULL ORDER BY rowid").map_err(sql)?;
    let mut rows = stmt.query([origin.tool()]).map_err(sql)?;
    while let Some(row) = rows.next().map_err(sql)? {
        let Ok(record) = serde_json::from_str::<Value>(&row.get::<_, String>(1).map_err(sql)?)
        else {
            continue;
        };
        let source = &record["imported_from"];
        if source["tool"] != origin.tool() {
            continue;
        }
        let same = match origin.foreign_session_id().filter(|s| !s.is_empty()) {
            Some(id) => source["foreign_session_id"] == id,
            None => source["path"] == origin.path(),
        };
        if same {
            return Ok(Some(SessionId(row.get(0).map_err(sql)?)));
        }
    }
    Ok(None)
}

pub fn import_foreign_history(
    db: &mut Connection,
    origin: &ForeignOrigin,
    messages: &[ForeignTurn],
    title: &str,
    cwd: Option<&str>,
    scope: &ImportScope<'_>,
) -> MaintenanceResult<ForeignImportResult> {
    if messages.len() > IMPORT_MAX_MESSAGES_PER_SESSION {
        return Err(bad("message limit exceeded"));
    }
    let id = new_session_id(None, 12).map_err(sql)?;
    let turns: Vec<_> = messages
        .iter()
        .map(|m| json!({"role":m.role(),"content":m.content()}))
        .collect();
    let data = json!({"id":id,"title":title,"cwd":cwd,"source":origin.tool(),"messages":turns});
    let mut v = validate(
        data.as_object().ok_or_else(|| bad("missing session"))?,
        &BTreeSet::new(),
        &mut 0usize,
        &mut 0usize,
    )
    .map_err(|e| bad(&e))?;
    let tx = begin(db, scope)?;
    if let Some(session_id) = find_foreign_import(&tx, origin)? {
        let owner: Option<String> = tx
            .query_row(
                "SELECT profile_name FROM sessions WHERE id=?",
                [&session_id.0],
                |r| r.get(0),
            )
            .map_err(sql)?;
        if owner
            .as_deref()
            .is_some_and(|p| !p.is_empty() && p != scope.profile)
        {
            return Err(refuse("permission_denied"));
        }
        return Ok(ForeignImportResult {
            session_id,
            already_imported: true,
        });
    }
    if retired_in(&tx, &id).map_err(sql)?
        || tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
                [&id],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sql)?
    {
        return Err(bad("foreign session id conflict"));
    }
    if tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE title=?)",
            [title],
            |r| r.get::<_, bool>(0),
        )
        .map_err(sql)?
    {
        v["title"] = json!(format!("{title} ({})", &id[id.len() - 12..]));
    }
    insert(&tx, &v, scope)?;
    let metadata = json!({"imported_from":origin.as_dict()});
    tx.execute(
        "UPDATE sessions SET origin_json=? WHERE id=?",
        params![metadata.to_string(), id],
    )
    .map_err(sql)?;
    tx.commit().map_err(sql)?;
    Ok(ForeignImportResult {
        session_id: SessionId(id),
        already_imported: false,
    })
}

crate::native::inputs::fields! {
    Msg {
        active,
        compacted,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Session {
        branched_from ["_branched_from"],
        last_active,
        reset_from ["_reset_from"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    CleanMessage {
        content,
        role,
        timestamp,
    }
    Raw {
        id || "",
        messages || [],
        project_id,
        source || "import",
        started_at,
        system_prompt,
    }
}

crate::native::inputs::required! {
    Item {
        messages,
        session,
    }
    Origin {
        path,
        tool,
    }
    OriginDict {
        tool,
    }
    Params {
        archived,
        auto_archived,
    }
    Row {
        id,
        parent_session_id,
        session_id,
    }
    Session {
        ended_at,
        id,
        turn_started_at,
    }
    Totals {
        bytes,
        messages,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Session {
        last_active ["last_active"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    CleanSession {
        model_config,
        started_at,
    }
    Imported {
        foreign_session_id,
        path,
        tool,
    }
    Origin {
        foreign_session_id,
    }
    Raw {
        parent_session_id || "",
    }
}

crate::native::inputs::assign! {
    CleanSession {
        set_id ["id"],
        set_model_config ["model_config"],
    }
    Item {
        set_session_id ["session_id"],
    }
    Params {
        set_auto_archived ["auto_archived"],
    }
    Session {
        set_turn_started_at ["turn_started_at"] => null,
    }
}

crate::native::inputs::normalized! {
    Raw {
        id_strip ["id"] trim true true => "",
        parent_session_id_strip ["parent_session_id"] trim true true => "",
    }
}
