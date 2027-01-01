//! Session lifecycle and metadata. History deletion is intentionally separate.
use super::{
    core::session_row_dict,
    prompt_refs::point_session_at_stored_text,
    sql_common::{escape_like, CONTINUATION_EDGE, RECOVERABLE_END_REASONS},
    turn_clock, worker_lifecycle,
};
use rusqlite::{params, Connection, OptionalExtension, Result, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const INTERNAL_LISTING_SOURCES: &[&str] = &["kanban", "tool", "oneshot"];
pub const SESSION_STATUS_COMPLETE: &str = "complete";
pub const SESSION_STATUS_INTERRUPTED: &str = "interrupted";
pub const SESSION_STATUS_ERROR: &str = "error";

pub fn classify_session_status(
    role: &str,
    has_tool_calls: bool,
    finish_reason: &str,
) -> &'static str {
    let role = role.trim().to_ascii_lowercase();
    match finish_reason.trim().to_ascii_lowercase().as_str() {
        "error" | "agent_error" | "content_filter" => SESSION_STATUS_ERROR,
        "interrupted" => SESSION_STATUS_INTERRUPTED,
        _ if matches!(role.as_str(), "user" | "tool") || role == "assistant" && has_tool_calls => {
            SESSION_STATUS_INTERRUPTED
        }
        _ => SESSION_STATUS_COMPLETE,
    }
}

pub fn create_session(
    db: &mut Connection,
    sid: &str,
    source: &str,
    fields: &Value,
    profile: &str,
    now: f64,
) -> Result<String> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    worker_lifecycle::insert_session_row_in_transaction(&tx, sid, source, fields, profile, now)?;
    tx.commit()?;
    Ok(sid.into())
}
pub fn get_session(db: &Connection, sid: &str) -> Result<Option<Value>> {
    db.query_row(
        "SELECT s.*,COALESCE(sp.prompt,s.system_prompt) AS _system_prompt_resolved,
        COALESCE(tp.prompt,s.tool_names) AS _tool_names_resolved FROM sessions s
        LEFT JOIN system_prompts sp ON sp.hash=s.system_prompt_hash
        LEFT JOIN system_prompts tp ON tp.hash=s.tool_names WHERE s.id=?",
        [sid],
        session_row_dict,
    )
    .optional()
}
pub fn resolve_session_id(db: &Connection, prefix: &str) -> Result<Option<String>> {
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
        [prefix],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(Some(prefix.into()));
    }
    let mut q = db.prepare(
        "SELECT id FROM sessions WHERE id LIKE ? ESCAPE '\\' ORDER BY started_at DESC LIMIT 2",
    )?;
    let ids = q
        .query_map([format!("{}%", escape_like(prefix))], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<Result<Vec<_>>>()?;
    Ok(if ids.len() == 1 {
        ids.into_iter().next()
    } else {
        None
    })
}
fn end(db: &Connection, sid: &str, reason: &str, when: f64, reset: bool) -> Result<bool> {
    if sid.is_empty() || !when.is_finite() {
        return Ok(false);
    }
    Ok(db.execute("UPDATE sessions SET ended_at=?1,end_reason=?2,runtime_generation=runtime_generation+1,
        revision=revision+1,turn_started_at=NULL WHERE id=?3 AND (ended_at IS NULL OR
        (?4 AND end_reason IN ('agent_close','ws_orphan_reap','superseded_by_resume','startup_orphan_reap')))",
        params![when,reason,sid,reset])?==1)
}
pub fn end_session(db: &Connection, sid: &str, reason: &str, when: f64) -> Result<bool> {
    end(db, sid, reason, when, false)
}
pub fn promote_to_session_reset(db: &Connection, sid: &str, when: f64) -> Result<bool> {
    end(db, sid, "session_reset", when, true)
}

pub(crate) fn lineage(db: &Connection, sid: &str) -> Result<Vec<String>> {
    // Walk both ways from the requested segment. Descending from its oldest
    // ancestor would cross into siblings and unrelated forked histories.
    let mut stmt = db.prepare(&format!(
        "WITH RECURSIVE
        ancestors(id) AS (SELECT ?1 UNION SELECT p.id FROM ancestors a
          JOIN sessions c ON c.id=a.id JOIN sessions p ON p.id=c.parent_session_id
          WHERE {CONTINUATION_EDGE}),
        descendants(id) AS (SELECT ?1 UNION SELECT c.id FROM descendants d
          JOIN sessions p ON p.id=d.id JOIN sessions c ON c.parent_session_id=p.id
          WHERE {CONTINUATION_EDGE})
        SELECT id FROM ancestors UNION SELECT id FROM descendants"
    ))?;
    let rows = stmt.query_map([sid], |r| r.get(0))?;
    rows.collect()
}
pub fn reopen_session(db: &mut Connection, sid: &str) -> Result<bool> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if super::write_guards::write_guards_reject(&tx, sid, false)? {
        return Ok(false);
    }
    tx.execute("UPDATE sessions SET model_config=json_set(COALESCE(model_config,'{}'),'$._reset_from',parent_session_id)
        WHERE parent_session_id=?1 AND COALESCE(source,'')!='tool' AND EXISTS(SELECT 1 FROM sessions p
        WHERE p.id=?1 AND p.end_reason='session_reset' AND p.started_at<=sessions.started_at)
        AND json_extract(model_config,'$._reset_from') IS NULL AND json_extract(model_config,'$._branched_from') IS NULL
        AND json_extract(model_config,'$._delegate_from') IS NULL",[sid])?;
    if tx.execute(
        "UPDATE sessions SET end_reason=NULL,ended_at=NULL,revision=revision+1 WHERE id=?",
        [sid],
    )? != 1
    {
        return Ok(false);
    }
    for id in lineage(&tx, sid)? {
        tx.execute(
            "UPDATE sessions SET archived=0 WHERE id=? AND archived=2",
            [id],
        )?;
    }
    turn_clock::restore_turn_clock(&tx, sid)?;
    tx.commit()?;
    Ok(true)
}
pub fn update_session_cwd(db: &Connection, sid: &str, cwd: &str) -> Result<bool> {
    Ok(db.execute("UPDATE sessions SET cwd=?,git_repo_root=NULL,git_branch=NULL,git_commit=NULL WHERE id=? AND cwd IS NOT ?",
        [cwd,sid,cwd])?>0)
}
pub fn publish_session_git_metadata(
    db: &Connection,
    sid: &str,
    cwd: &str,
    root: &str,
    branch: &str,
    commit: &str,
) -> Result<bool> {
    Ok(db.execute(
        "UPDATE sessions SET git_repo_root=?,git_branch=?,git_commit=? WHERE id=? AND cwd=?",
        [root, branch, commit, sid, cwd],
    )? > 0)
}
pub fn backfill_null_session_profiles(db: &Connection, profile: &str) -> Result<usize> {
    if profile.trim().is_empty() {
        return Ok(0);
    }
    db.execute(
        "UPDATE sessions SET profile_name=? WHERE profile_name IS NULL OR TRIM(profile_name)=''",
        [profile.trim()],
    )
}
pub fn touch_session_activity(
    db: &mut Connection,
    sid: &str,
    when: f64,
    description: Option<&str>,
    provenance: Option<&str>,
    start: Option<f64>,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    turn_clock::stamp_activity(&tx, sid, when, description, provenance, start)?;
    tx.commit()
}
pub fn clear_session_activity_labels(db: &mut Connection, sid: &str) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    turn_clock::clear_activity(&tx, sid)?;
    tx.commit()
}
fn store_text(db: &mut Connection, sid: &str, column: &str, payload: Option<&str>) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let hash = payload.map(|s| format!("{:x}", Sha256::digest(s.as_bytes())));
    if let Some(h) = &hash {
        tx.execute(
            "INSERT OR IGNORE INTO system_prompts(hash,prompt) VALUES(?,?)",
            params![h, payload],
        )?;
    }
    point_session_at_stored_text(&tx, sid, column, hash.as_deref())?;
    tx.commit()
}
pub fn update_system_prompt(db: &mut Connection, sid: &str, prompt: Option<&str>) -> Result<()> {
    store_text(db, sid, "system_prompt_hash", prompt)
}
pub fn update_session_tool_names(db: &mut Connection, sid: &str, pin: &Value) -> Result<()> {
    let payload = (!pin.is_null()).then(|| pin.to_string());
    store_text(db, sid, "tool_names", payload.as_deref())
}
pub fn parse_model_config(raw: &Value) -> Value {
    let v = match raw.as_str() {
        Some(s) => serde_json::from_str(s).unwrap_or_default(),
        None => raw.clone(),
    };
    if v.is_object() {
        v
    } else {
        json!({})
    }
}
fn patch_config(
    db: &mut Connection,
    sid: &str,
    patch: &Value,
    model: Option<&str>,
) -> Result<bool> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(row) = get_session(&tx, sid)? else {
        return Ok(false);
    };
    let mut cfg = parse_model_config(&row["model_config"]);
    let map = cfg.as_object_mut().ok_or(rusqlite::Error::InvalidQuery)?;
    for (k, v) in patch.as_object().ok_or(rusqlite::Error::InvalidQuery)? {
        if v.is_null() {
            map.remove(k);
        } else {
            map.insert(k.clone(), v.clone());
        }
    }
    let raw = if map.is_empty() {
        None
    } else {
        Some(cfg.to_string())
    };
    tx.execute(
        "UPDATE sessions SET model=COALESCE(?,model),model_config=? WHERE id=?",
        params![model, raw, sid],
    )?;
    tx.commit()?;
    Ok(true)
}
pub fn patch_session_model_config(db: &mut Connection, sid: &str, patch: &Value) -> Result<bool> {
    patch_config(db, sid, patch, None)
}
pub fn update_session_model(
    db: &mut Connection,
    sid: &str,
    model: &str,
    provider: Option<&str>,
    url: Option<&str>,
    mode: Option<&str>,
) -> Result<bool> {
    let mut patch = json!({"browser_model_lock":null});
    if !model.is_empty() {
        patch["model"] = json!(model);
    }
    if let Some(p) = provider.filter(|s| !s.is_empty()) {
        patch["provider"] = json!(p);
        patch["base_url"] = json!(url.filter(|s| !s.is_empty()));
        patch["api_mode"] = json!(mode.filter(|s| !s.is_empty()));
        patch["gateway_runtime"] = json!({"provider":p,"base_url":patch["base_url"],"api_mode":patch["api_mode"],"model":(!model.is_empty()).then_some(model)});
    }
    patch_config(db, sid, &patch, Some(model))
}
pub fn get_session_model_config_value(
    db: &Connection,
    sid: &str,
    key: &str,
    default: Value,
) -> Result<Value> {
    Ok(get_session(db, sid)?
        .and_then(|row| parse_model_config(&row["model_config"]).get(key).cloned())
        .unwrap_or(default))
}
fn set_lineage(db: &mut Connection, sid: &str, column: &str, value: f64) -> Result<Vec<String>> {
    if !matches!(column, "archived" | "pinned" | "hidden" | "last_read_at") || !value.is_finite() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut changed = Vec::new();
    for id in lineage(&tx, sid)? {
        if tx.execute(
            &format!("UPDATE sessions SET {column}=?1 WHERE id=?2 AND {column} IS NOT ?1"),
            params![value, id],
        )? > 0
        {
            changed.push(id);
        }
    }
    tx.commit()?;
    Ok(changed)
}
pub fn set_session_archived(db: &mut Connection, sid: &str, archived: bool) -> Result<Vec<String>> {
    set_lineage(db, sid, "archived", u8::from(archived) as f64)
}
pub fn set_session_pinned(db: &mut Connection, sid: &str, pinned: bool) -> Result<bool> {
    Ok(!set_lineage(db, sid, "pinned", u8::from(pinned) as f64)?.is_empty())
}
pub fn set_session_hidden(db: &mut Connection, sid: &str, hidden: bool) -> Result<bool> {
    Ok(!set_lineage(db, sid, "hidden", u8::from(hidden) as f64)?.is_empty())
}
pub fn set_session_read(db: &mut Connection, sid: &str, read: bool, now: f64) -> Result<bool> {
    Ok(!set_lineage(db, sid, "last_read_at", if read { now } else { 0. })?.is_empty())
}
pub fn session_unread(row: &Value) -> bool {
    row["last_read_at"].as_f64().is_some_and(|n| {
        row["last_active"]
            .as_f64()
            .or_else(|| row["started_at"].as_f64())
            .unwrap_or(0.)
            > n
    })
}
pub fn unarchive_recoverable_session(db: &mut Connection, sid: &str) -> Result<bool> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(row) = get_session(&tx, sid)? else {
        return Ok(false);
    };
    if !RECOVERABLE_END_REASONS.contains(&row["end_reason"].as_str().unwrap_or("")) {
        return Ok(false);
    }
    let mut changed = false;
    for id in lineage(&tx, sid)? {
        changed |= tx.execute(
            "UPDATE sessions SET archived=0 WHERE id=? AND archived=2",
            [id],
        )? > 0;
    }
    tx.commit()?;
    Ok(changed)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        archived,
        hidden,
        title || "",
    }
    Session {
        model_config,
        source || "",
    }
}

pub const ORPHAN_ADOPTION_MAX_GAP_S: f64 = 900.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    SessionRow {
        last_active,
        last_read_at,
        started_at,
    }
}

crate::native::inputs::required! {
    Exact {
        id,
    }
    Row {
        count,
        finish_reason,
        has_tool_calls,
        id,
        role,
        session_id,
        source,
    }
    Tip {
        id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    SessionRow {
        last_active_or_started_at ["last_active", "started_at"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        branched_from ["_branched_from"],
        delegate_from ["_delegate_from"],
    }
    Tip {
        end_reason || "",
    }
}

crate::native::inputs::edits! {
    Session {
        pop_preview_raw remove ["_preview_raw"] => "",
    }
}

crate::native::inputs::assign! {
    Patch {
        set_model ["model"],
    }
    Session {
        set_preview ["preview"],
        set_unread ["unread"],
    }
}

crate::native::inputs::checks! {
    Config {
        has_branched_from ["_branched_from"] truthy,
        has_delegate_from ["_delegate_from"] truthy,
    }
}

crate::native::inputs::normalized! {
    Session {
        source_strip ["source"] trim true true => "",
    }
}
