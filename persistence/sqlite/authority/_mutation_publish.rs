use super::{
    _local,
    _runtime::{refuse, sql_error, RuntimeResult},
    _runtime_guards::{has_active_branch_turn, require_branchable},
    _runtime_picks::{local_snapshot, policy_picks},
};
use crate::persistence::{
    authority::bindings::{local_session_id, NewSessionBinding, SessionBindingInput},
    sqlite::conversation::_store::{
        local::POLICY_PREFIX,
        titles,
        todo::get_latest_todo_result,
        uid_projection::{active, id, stored_rows},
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
    let snap = local_snapshot(tx, sid, true)?;
    let parent = snap["target"].as_str().ok_or_else(|| refuse("not_found"))?;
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
    _local::reset_target(
        tx,
        parent,
        entry.as_object().ok_or_else(|| refuse("invalid_params"))?,
    )?;
    Ok(json!({"target_session_id":child,"previous_target_session_id":parent}))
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
    if has_active_branch_turn(tx, &ids)? {
        return Err(refuse("runtime_coordination_required"));
    }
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
    if !prepared.is_null() {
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
    } else if policy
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
    tx.execute(
        "UPDATE state_meta SET value=json_set(value,'$.picks',json(?)) WHERE key=?",
        params![json!(picks).to_string(), format!("{POLICY_PREFIX}{child}")],
    )
    .map_err(sql_error)?;
    let mut rows: Vec<_> = stored_rows(tx, parent)
        .map_err(sql_error)?
        .into_iter()
        .filter(active)
        .collect();
    if let Some(rid) = payload["through_message_id"].as_i64() {
        let mut end = rows
            .iter()
            .position(|r| id(r) == Some(rid))
            .ok_or_else(|| refuse("invalid_params"))?
            + 1;
        while end < rows.len() && rows[end]["role"] == "tool" {
            end += 1;
        }
        rows.truncate(end);
    }
    let mut fork = 0;
    for (seq, row) in rows.iter_mut().enumerate() {
        if !row["display_order"].is_null() || row["compacted"] == true || row["compacted"] == 1 {
            return Err(refuse("runtime_coordination_required"));
        }
        let body = row
            .as_object_mut()
            .ok_or_else(|| refuse("storage_unavailable"))?;
        for k in ["id", "_row_id", "session_id"] {
            body.remove(k);
        }
        tx.execute(
            "INSERT INTO messages(session_id,seq,body) VALUES(?,?,?)",
            params![child, seq, row.to_string()],
        )
        .map_err(sql_error)?;
        fork = tx.last_insert_rowid();
    }
    let todos = get_latest_todo_result(tx, child, None)
        .map_err(sql_error)?
        .unwrap_or_else(|| json!({"revision":0,"todos":[]}).to_string());
    tx.execute("UPDATE sessions SET row_count=?,phase=?,todos=?,parent_session_id=?,model_config=? WHERE id=?",params![rows.len(),if rows.is_empty(){"new"}else{"complete"},todos,parent,json!({"_branched_from":parent,"_fork_after_row_id":fork}).to_string(),child]).map_err(sql_error)?;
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
    titles::set_in_transaction(tx, child, Some(&title), source).map_err(sql_error)?;
    Ok(json!({"branched_session_id":child,"copied_messages":rows.len()}))
}
