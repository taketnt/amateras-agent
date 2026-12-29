//! Commit the mutation and its replay receipt under the same epoch fence.
use super::{
    _mutation_publish,
    _runtime::{self, refuse, sql_error, RuntimeResult},
    _runtime_guards::require_idle,
    _runtime_picks,
};
use crate::persistence::{
    authority::runtime::{mutation_receipt_key, parse_mutation, parse_project_membership},
    sqlite::conversation::_store::{
        local::POLICY_PREFIX,
        local_lineage::validate_local_lineage,
        model_config::compression_tip_on,
        mutation_transcript::rewind_in_transaction,
        sql_common::resume_lineage_ids,
        titles,
        uid_projection::{active, id, stored_rows},
    },
};
use rusqlite::{params, Connection, Transaction};
use serde_json::{json, Value};

#[allow(clippy::too_many_arguments)]
pub fn mutate_runtime_session(
    db: &mut Connection,
    epoch: u64,
    principal: &str,
    sid: &str,
    request: &str,
    expected_revision: i64,
    command: &Value,
    expected_generation: Option<i64>,
) -> RuntimeResult<Value> {
    for s in [principal, sid, request] {
        _runtime::text(s)?;
    }
    let op = command["operation"]
        .as_str()
        .ok_or_else(|| refuse("invalid_params"))?;
    let parsed = parse_mutation(op, &command["payload"])?;
    if expected_revision < 0
        || expected_generation.is_some_and(|n| n < 0)
        || parsed.requires_generation() && expected_generation.is_none()
    {
        return Err(refuse("invalid_params"));
    }
    let payload = parsed.payload();
    let (key, digest) = mutation_receipt_key(
        principal,
        sid,
        request,
        op,
        &payload,
        Some(expected_revision),
        expected_generation,
    );
    let payload = Value::Object(payload);
    _runtime::write(db, |tx| {
        _runtime::epoch(tx, epoch)?;
        if let Some(result) = _runtime::replay_mutation_receipt(tx, &key, &digest)? {
            return Ok(json!({"result":result,"replayed":true,"gone":null}));
        }
        let (rev, generation) = _runtime::session(tx, sid)?;
        if rev != expected_revision {
            return Err(refuse("revision_conflict"));
        }
        if expected_generation.is_some_and(|n| n != generation) {
            return Err(refuse("stale_generation"));
        }
        let target = if let Some(raw) = _runtime::meta(tx, &format!("{POLICY_PREFIX}{sid}"))? {
            let receipt = _runtime::decode(&raw)?;
            if receipt["principal_id"] != principal {
                return Err(refuse("permission_denied"));
            }
            validate_local_lineage(tx, &receipt).map_err(refuse)?
        } else {
            sid.to_owned()
        };
        let archived: bool = tx
            .query_row("SELECT archived FROM sessions WHERE id=?", [sid], |r| {
                r.get(0)
            })
            .map_err(sql_error)?;
        let prepared = &command["prepared"];
        let mut affected = vec![sid.to_owned(), target.clone()];
        let mut result = match op {
            "rename" | "sidebar" | "archive" => {
                affected = resume_lineage_ids(tx, sid).map_err(sql_error)?;
                metadata(tx, sid, &affected, &payload)?
            }
            "rewind" => {
                require_idle(tx, &affected)?;
                rewind(tx, sid, &target, &payload)?
            }
            "branch" => {
                affected.truncate(1);
                _mutation_publish::branch_in_transaction(tx, sid, &payload, prepared)?
            }
            "reset" => _mutation_publish::reset_in_transaction(tx, sid)?,
            "model" | "reasoning" | "workspace" | "editor_mcp" | "edit_policy" => {
                _runtime_picks::policy_in_transaction(tx, sid, op, &payload, prepared)?
            }
            _ => return Err(refuse("runtime_coordination_required")),
        };
        affected.sort();
        affected.dedup();
        for id in &affected {
            tx.execute(
                "UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id=?",
                [id],
            )
            .map_err(sql_error)?;
        }
        let (updated, current) = _runtime::session(tx, sid)?;
        result["session_id"] = json!(sid);
        result["revision"] = json!(updated);
        result["execution_generation"] = json!(current);
        result["operation"] = json!(op);
        let gone = if !archived && payload["archived"] == true {
            json!({"session_ids":affected,"reason":"archive"})
        } else {
            Value::Null
        };
        tx.execute(
            "INSERT INTO state_meta(key,value) VALUES(?,?)",
            params![key, json!({"digest":digest,"result":result}).to_string()],
        )
        .map_err(sql_error)?;
        Ok(json!({"result":result,"replayed":false,"gone":gone}))
    })
}

fn metadata(
    tx: &Transaction<'_>,
    sid: &str,
    ids: &[String],
    payload: &Value,
) -> RuntimeResult<Value> {
    let mut result = json!({});
    for (key, v) in payload
        .as_object()
        .ok_or_else(|| refuse("invalid_params"))?
    {
        match key.as_str() {
            "title" => {
                let tip = compression_tip_on(tx, sid).map_err(sql_error)?;
                if !titles::set_in_transaction(tx, &tip, v.as_str(), "user").map_err(sql_error)? {
                    return Err(refuse("revision_conflict"));
                }
                let title = titles::get_session_title(tx, &tip).map_err(sql_error)?;
                if title.is_none() {
                    for id in ids {
                        titles::set_in_transaction(tx, id, None, "user").map_err(sql_error)?;
                    }
                }
                result[key] = json!(title);
            }
            "project_membership" => {
                let member = parse_project_membership(v)?;
                for id in ids {
                    tx.execute(
                        "UPDATE sessions SET project_id=? WHERE id=?",
                        params![member.stored_value(), id],
                    )
                    .map_err(sql_error)?;
                }
                result[key] = member.to_wire();
                result["project_id"] = json!(member.stored_value());
            }
            "hidden" | "pinned" | "archived" | "unread" => {
                let flag = v.as_bool().ok_or_else(|| refuse("invalid_params"))?;
                let statement=match key.as_str(){
"hidden"=>"UPDATE sessions SET hidden=? WHERE id=?",
"pinned"=>"UPDATE sessions SET pinned=? WHERE id=?",
"archived"=>"UPDATE sessions SET archived=? WHERE id=?",
_=>"UPDATE sessions SET last_read_at=CASE WHEN ? THEN 0.0 ELSE (julianday('now')-2440587.5)*86400 END WHERE id=?"
};
                for id in ids {
                    tx.execute(statement, params![flag, id])
                        .map_err(sql_error)?;
                }
                result[key] = json!(flag);
            }
            _ => return Err(refuse("runtime_coordination_required")),
        }
    }
    Ok(result)
}

fn rewind(tx: &Transaction<'_>, sid: &str, target: &str, payload: &Value) -> RuntimeResult<Value> {
    let rid = payload["target_message_id"]
        .as_i64()
        .ok_or_else(|| refuse("invalid_params"))?;
    let rows = stored_rows(tx, target).map_err(sql_error)?;
    let ids: Vec<_> = rows.iter().filter(|r| active(r)).filter_map(id).collect();
    let row = rows
        .iter()
        .find(|r| active(r) && id(r) == Some(rid) && r["role"] == "user")
        .ok_or_else(|| refuse("invalid_params"))?;
    if payload["preserve_compaction_handoff"] == true
        || row["compacted"] == true
        || row["compacted"] == 1
    {
        return Err(refuse("runtime_coordination_required"));
    }
    let rev = tx
        .query_row("SELECT revision FROM sessions WHERE id=?", [target], |r| {
            r.get(0)
        })
        .map_err(sql_error)?;
    let removed =
        rewind_in_transaction(tx, target, rid, &ids, &row["content"], rev).map_err(sql_error)?;
    let head = ids[..ids.len() - removed.len()].last();
    tx.execute(
        "UPDATE sessions SET runtime_generation=runtime_generation+1 WHERE id=?",
        [sid],
    )
    .map_err(sql_error)?;
    Ok(
        json!({"rewound_count":removed.len(),"target_message":row,"new_head_id":head,"replacement_message_id":null}),
    )
}
