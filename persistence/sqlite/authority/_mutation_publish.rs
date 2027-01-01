use super::{
    _local,
    _runtime::{refuse, sql_error, RuntimeResult},
    _runtime_guards::{active_turn_transcript_mark, has_active_branch_turn, require_branchable},
    _runtime_picks::{local_snapshot, policy_picks},
};
use crate::persistence::{
    authority::bindings::{local_session_id, NewSessionBinding, SessionBindingInput},
    sqlite::conversation::_store::{
        compaction_display::joined_rows,
        local::POLICY_PREFIX,
        titles,
        todo::get_latest_todo_result,
        uid_projection::{active, flag, id, stored_rows},
    },
};
use rusqlite::{params, Transaction};
use serde_json::{json, Value};
fn fresh(tx: &Transaction<'_>) -> RuntimeResult<(String, String)> {
    tx.query_row(
        "SELECT lower(hex(randomblob(16))),strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .map_err(sql_error)
}

pub fn reset_in_transaction(tx: &Transaction<'_>, sid: &str) -> RuntimeResult<Value> {
    let snap = local_snapshot(tx, sid, false)?;
    let parent = snap["target"].as_str().ok_or_else(|| refuse("not_found"))?;
    // Orphan retirement and target publication must roll back together.
    use crate::persistence::sqlite::workers::_runtime_workers::{
        discard_orphan_workers_on_reset, reset_lineage,
    };
    let family = reset_lineage(tx, sid, parent).map_err(|_| refuse("storage_unavailable"))?;
    discard_orphan_workers_on_reset(tx, &family).map_err(|_| refuse("storage_unavailable"))?;
    super::_runtime_guards::require_target_advanceable(tx, &family)?;
    let (child, now) = fresh(tx)?;
    let previous = &snap["receipt"]["entry"];
    let mut entry =
        json!({"session_id":child,"created_at":now,"updated_at":now,"is_fresh_reset":true});
    for key in [
        "origin",
        "session_key",
        "platform",
        "chat_type",
        "display_name",
    ] {
        entry[key] = previous[key].clone();
    }
    if entry["session_key"].is_null() {
        entry["session_key"] = snap["receipt"]["route"].clone()
    }
    _local::reset_target(
        tx,
        parent,
        entry.as_object().ok_or_else(|| refuse("invalid_params"))?,
    )?;
    Ok(json!({"target_session_id":child,"previous_target_session_id":parent}))
}

fn completes_turn(row: &Value) -> bool {
    if row["display_kind"] == "hidden" {
        return row["role"] == "user" && flag(&row["_compressed_summary"]);
    }
    let calls = &row["tool_calls"];
    row["role"] == "assistant"
        && (calls.is_null()
            || calls.as_array().is_some_and(Vec::is_empty)
            || matches!(calls.as_str(), Some("" | "[]")))
        && !matches!(
            row["finish_reason"].as_str(),
            Some(
                "incomplete"
                    | "verification_required"
                    | "background_completion_pending"
                    | "verify_hook_continue"
                    | "kanban_terminal_required"
            )
        )
}

// A claim freezes the pre-turn watermark across all sessions. A compressed
// segment can start above it, even though the turn has not yet completed.
fn active_ceiling(
    tx: &Transaction<'_>,
    target: &str,
    rows: &[Value],
    mark: Option<i64>,
) -> RuntimeResult<i64> {
    if let Some(mark) = mark {
        if let Some(last) = rows
            .iter()
            .rev()
            .filter(|r| active(r))
            .filter_map(id)
            .find(|k| *k <= mark)
        {
            return Ok(last);
        }
        let in_place = rows
            .iter()
            .any(|r| flag(&r["compacted"]) && id(r).is_some_and(|i| i <= mark));
        let moved = in_place
            || tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions c JOIN sessions p
                ON p.id=c.parent_session_id WHERE c.id=? AND p.end_reason='compression')",
                    [target],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sql_error)?;
        if !moved {
            return Ok(0);
        }
    }
    Ok(rows
        .iter()
        .rev()
        .find(|r| active(r) && completes_turn(r))
        .and_then(id)
        .unwrap_or(0))
}

fn branch_rows(
    tx: &Transaction<'_>,
    target: &str,
    ids: &[String],
    through: Option<i64>,
) -> RuntimeResult<Vec<Value>> {
    let mut rows = stored_rows(tx, target).map_err(sql_error)?;
    let joins = joined_rows(&rows);
    let replies: std::collections::HashSet<i64> = joins.values().flatten().copied().collect();
    let ceiling = if has_active_branch_turn(tx, ids)? {
        active_ceiling(tx, target, &rows, active_turn_transcript_mark(tx, ids)?)?
    } else {
        i64::MAX
    };
    let limit = if let Some(bound) = through {
        let index = rows
            .binary_search_by_key(&bound, |r| id(r).unwrap_or_default())
            .map_err(|_| refuse("invalid_params"))?;
        let row = &rows[index];
        if !active(row) && !replies.contains(&bound) {
            return Err(refuse("invalid_params"));
        }
        if bound > ceiling {
            return Err(refuse("session_busy"));
        }
        // Only an assistant boundary owns the contiguous active tool results.
        if active(row) && row["role"] == "assistant" {
            rows[index + 1..]
                .iter()
                .filter(|r| active(r))
                .take_while(|r| r["role"] == "tool" && id(r).is_some_and(|i| i <= ceiling))
                .filter_map(id)
                .last()
                .unwrap_or(bound)
        } else {
            bound
        }
    } else {
        ceiling
    };
    rows.retain(|r| {
        id(r).is_some_and(|k| {
            k <= limit && !joins.contains_key(&k) && (active(r) || replies.contains(&k))
        })
    });
    Ok(rows)
}

pub fn branch_in_transaction(
    tx: &Transaction<'_>,
    sid: &str,
    payload: &Value,
    prepared: &Value,
) -> RuntimeResult<Value> {
    let snap = local_snapshot(tx, sid, false)?;
    let parent = snap["target"].as_str().ok_or_else(|| refuse("not_found"))?;
    let ids = [sid.to_owned(), parent.to_owned()];
    require_branchable(tx, &ids)?;
    if !prepared.is_null() && prepared["snapshot"] != snap {
        return Err(refuse("revision_conflict"));
    }
    let through = match payload.get("through_message_id") {
        None => None,
        Some(v) => Some(
            v.as_i64()
                .filter(|n| *n > 0)
                .ok_or_else(|| refuse("invalid_params"))?,
        ),
    };
    let mut rows = branch_rows(tx, parent, &ids, through)?;
    let old = _local::receipt(tx, sid)?;
    let (nonce, now) = fresh(tx)?;
    let request = prepared["request_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("branch:{nonce}"));
    let child = local_session_id(&old.profile_id, &old.principal_id, &request);
    let mut policy = old.policy.clone();
    if policy.contains_key("edit_approval_policy") {
        policy.insert("edit_approval_policy".into(), json!("ask"));
    }
    let plain = prepared.is_null()
        || prepared
            .as_object()
            .is_some_and(|m| m.len() == 1 && m.contains_key("snapshot"));
    if !plain {
        if prepared["child"] != child.0
            || prepared["parent_editor_mcp_json"] != snap["receipt"]["policy"]["editor_mcp_json"]
        {
            return Err(refuse("revision_conflict"));
        }
        for key in ["editor_mcp_json", "toolsets", "config_secret_ref"] {
            policy.insert(
                key.into(),
                prepared
                    .get(key)
                    .ok_or_else(|| refuse("invalid_params"))?
                    .clone(),
            );
        }
    } else if payload.get("mcp_servers").is_some()
        || policy
            .get("editor_mcp_json")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    {
        return Err(refuse("runtime_coordination_required"));
    }
    let prefix = old
        .route
        .strip_suffix(sid)
        .filter(|s| s.ends_with(':'))
        .ok_or_else(|| refuse("runtime_coordination_required"))?;
    let route = format!("{prefix}{}", child.0);
    let origin = json!({"platform":"local","chat_id":child.0,"user_id":old.principal_id,"chat_type":"dm","profile":snap["receipt"]["entry"]["origin"]["profile"]});
    let entry = json!({"session_key":route,"session_id":child.0,"created_at":now,"updated_at":now,"platform":"local","chat_type":"dm","origin":origin});
    let binding = NewSessionBinding::new(SessionBindingInput {
        profile_id: old.profile_id,
        principal_id: old.principal_id,
        request_id: request,
        session_id: child.clone(),
        route,
        entry: entry
            .as_object()
            .cloned()
            .ok_or_else(|| refuse("invalid_params"))?,
        policy,
        created_source: None,
        legacy_session_id: None,
        lineage: None,
    })
    .map_err(|_| refuse("invalid_params"))?;
    if !_local::reserve(tx, &binding, None, None)?.created {
        return Err(refuse("admission_conflict"));
    }
    let child = &child.0;
    let mut picks: Vec<_> = policy_picks(tx, sid)?.into_iter().collect();
    picks.sort();
    let updated = tx
        .execute(
            "UPDATE state_meta SET value=json_set(value,'$.picks',json(?)) WHERE key=?",
            params![json!(picks).to_string(), format!("{POLICY_PREFIX}{child}")],
        )
        .map_err(sql_error)?;
    if updated != 1 {
        return Err(refuse("storage_unavailable"));
    }
    let mut fork = 0;
    let mut insert = tx
        .prepare("INSERT INTO messages(session_id,seq,body) VALUES(?,?,?)")
        .map_err(sql_error)?;
    for (seq, row) in rows.iter_mut().enumerate() {
        let body = row
            .as_object_mut()
            .ok_or_else(|| refuse("storage_unavailable"))?;
        for k in ["id", "_row_id", "session_id", "display_order"] {
            body.remove(k);
        }
        body.insert("active".into(), json!(1));
        body.insert("compacted".into(), json!(0));
        if insert
            .execute(params![child, seq, row.to_string()])
            .map_err(sql_error)?
            != 1
        {
            return Err(refuse("storage_unavailable"));
        }
        fork = tx.last_insert_rowid();
    }
    let todos = get_latest_todo_result(tx, child, None)
        .map_err(sql_error)?
        .unwrap_or_else(|| json!({"revision":0,"todos":[]}).to_string());
    let phase = if rows.is_empty() { "new" } else { "complete" };
    let config = json!({"_branched_from":parent,"_fork_after_row_id":fork});
    let changed=tx.execute(
        "UPDATE sessions SET system_prompt_hash=(SELECT system_prompt_hash FROM sessions WHERE id=?1),
            row_count=?2,phase=?3,todos=?4,parent_session_id=?1,model_config=?5 WHERE id=?6",
        params![parent,rows.len(),phase,todos,config.to_string(),child],
    ).map_err(sql_error)?;
    if changed != 1 {
        return Err(refuse("storage_unavailable"));
    }
    let (title, source) = if let Some(s) = payload["title"].as_str().filter(|s| !s.is_empty()) {
        (s.to_owned(), "user")
    } else {
        let base = titles::get_session_title(tx, parent).map_err(sql_error)?;
        (
            titles::get_next_title_in_lineage(tx, base.as_deref().unwrap_or("branch"))
                .map_err(sql_error)?,
            "derived",
        )
    };
    if !titles::set_in_transaction(tx, child, Some(&title), source).map_err(sql_error)? {
        return Err(refuse("revision_conflict"));
    }
    Ok(json!({"branched_session_id":child,"copied_messages":rows.len()}))
}
