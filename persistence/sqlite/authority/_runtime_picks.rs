//! Receipt-backed model selection and optimistic refresh of frozen session policy.
use super::{
    _runtime::{
        decode, epoch, meta, put, refuse, replay_mutation_receipt, session, sql_error, text,
        RuntimeResult,
    },
    _runtime_guards::{require_idle, require_target_advanceable},
};
use crate::persistence::{
    authority::{
        admissions::Object,
        runtime::{
            parse_mutation, ChatPickParams, ChatPickPreparation, DeferredPick, SessionRuntimeState,
            StoredDeferredPick,
        },
    },
    core::canonical::canonical_dumps,
    sqlite::conversation::_store::{
        local::{local_conversation_ids, POLICY_PREFIX},
        local_lineage::validate_local_lineage,
    },
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const DEFERRED_PICK_PREFIX: &str = "gateway.deferred_pick.v1.";

pub fn local_snapshot(db: &Connection, sid: &str, advance: bool) -> RuntimeResult<Value> {
    let raw = meta(db, &format!("{POLICY_PREFIX}{sid}"))?
        .ok_or_else(|| refuse("runtime_coordination_required"))?;
    let receipt = decode(&raw)?;
    let target = validate_local_lineage(db, &receipt).map_err(refuse)?;
    if advance {
        require_target_advanceable(db, &[sid.to_owned(), target.clone()])?;
    }
    let revision = session(db, &target)?.0;
    Ok(json!({"receipt":receipt,"target":target,"target_revision":revision}))
}
pub fn validate_prepared(db: &Connection, sid: &str, prepared: &Value) -> RuntimeResult<Value> {
    if !prepared["snapshot"].is_object() {
        return Err(refuse("runtime_coordination_required"));
    }
    let current = local_snapshot(db, sid, true)?;
    if prepared["snapshot"] != current {
        return Err(refuse("revision_conflict"));
    }
    Ok(current)
}

fn commit_policy(db: &Connection, sid: &str, prepared: &Value) -> RuntimeResult<(String, i64)> {
    if db.is_autocommit() || !prepared["policy"].is_object() {
        return Err(refuse("runtime_coordination_required"));
    }
    let mut snapshot = validate_prepared(db, sid, prepared)?;
    let target = snapshot["target"]
        .as_str()
        .ok_or_else(|| refuse("not_found"))?
        .to_owned();
    let generation = session(db, sid)?
        .1
        .checked_add(1)
        .ok_or_else(|| refuse("stale_generation"))?;
    snapshot["receipt"]["policy"] = prepared["policy"].clone();
    if db
        .execute(
            "UPDATE state_meta SET value=?1 WHERE key=?2",
            params![
                canonical_dumps(&snapshot["receipt"]),
                format!("{POLICY_PREFIX}{sid}")
            ],
        )
        .map_err(sql_error)?
        != 1
    {
        return Err(refuse("revision_conflict"));
    }
    if db
        .execute(
            "UPDATE sessions SET runtime_generation=?1 WHERE id=?2 AND runtime_generation=?3",
            params![generation, sid, generation - 1],
        )
        .map_err(sql_error)?
        != 1
    {
        return Err(refuse("stale_generation"));
    }
    Ok((target, generation))
}

/// A pending pick read in this same transaction must not silently survive
/// a newer selection, including if a trigger ignores the update.
fn supersede(db: &Connection, key: &str, remainder: Option<Value>) -> RuntimeResult<()> {
    let changed = match remainder {
        Some(value) => db.execute(
            "UPDATE state_meta SET value=? WHERE key=?",
            params![canonical_dumps(&value), key],
        ),
        None => db.execute("DELETE FROM state_meta WHERE key=?", [key]),
    }
    .map_err(sql_error)?;
    if changed != 1 {
        return Err(refuse("revision_conflict"));
    }
    Ok(())
}

pub fn policy_in_transaction(
    db: &Connection,
    sid: &str,
    operation: &str,
    payload: &Value,
    prepared: &Value,
) -> RuntimeResult<Value> {
    if !matches!(
        operation,
        "model" | "reasoning" | "workspace" | "editor_mcp" | "edit_policy"
    ) {
        return Err(refuse("invalid_params"));
    }
    parse_mutation(operation, payload)?;
    if let Some(expected) = prepared.get("pending_raw") {
        if meta(db, &format!("{DEFERRED_PICK_PREFIX}{sid}"))?.as_deref()
            != Some(expected.as_str().ok_or_else(|| refuse("invalid_params"))?)
        {
            return Err(refuse("revision_conflict"));
        }
    }
    let (target, generation) = commit_policy(db, sid, prepared)?;
    let mut out = json!({"execution_generation":generation});
    let key = format!("{DEFERRED_PICK_PREFIX}{sid}");
    match operation {
        "model" => {
            let model = prepared["policy"]["model"]
                .as_str()
                .ok_or_else(|| refuse("invalid_params"))?;
            let config = decode(
                prepared["policy"]["config_json"]
                    .as_str()
                    .ok_or_else(|| refuse("invalid_params"))?,
            )?;
            let provider = config["model"]["provider"]
                .as_str()
                .ok_or_else(|| refuse("invalid_params"))?;
            if db.execute("UPDATE sessions SET model=?1,model_config=json_set(coalesce(nullif(model_config,''),'{}'),'$.provider',?2) WHERE id=?3 AND json_type(coalesce(nullif(model_config,''),'{}'))='object'",params![model,provider,target]).map_err(sql_error)?!=1{return Err(refuse("storage_unavailable"))}
            if let Some(raw) = meta(db, &key)? {
                let current = decode(&raw)?;
                let keep = payload.get("reasoning").is_none() && !current["reasoning"].is_null();
                supersede(
                    db,
                    &key,
                    keep.then(|| json!({"reasoning":current["reasoning"]})),
                )?;
            }
            out["model"] = model.into();
            out["provider"] = provider.into();
            if let Some(v) = payload.get("reasoning") {
                out["effort"] = v.clone();
            }
        }
        // Typed commands run before a durable selection. That selection's
        // own level still belongs to the destination model.
        "reasoning" if prepared["keep_deferred"] == true => {
            out["effort"] = payload["effort"].clone();
        }
        "reasoning" => {
            if let Some(raw) = meta(db, &key)? {
                let mut pick = decode(&raw)?;
                if let Some(m) = pick.as_object_mut() {
                    m.remove("reasoning");
                }
                if let Some(m) = pick.get_mut("payload").and_then(Value::as_object_mut) {
                    m.remove("reasoning");
                }
                supersede(
                    db,
                    &key,
                    pick.get("application_id").is_some().then_some(pick),
                )?;
            }
            out["effort"] = payload["effort"].clone();
        }
        "workspace" => {
            let cwd = prepared["policy"]["cwd"]
                .as_str()
                .ok_or_else(|| refuse("invalid_params"))?;
            let branch = prepared["git"]["branch"].as_str().filter(|s| !s.is_empty());
            let root = prepared["git"]["root"].as_str().filter(|s| !s.is_empty());
            let mut ids: HashSet<_> = local_conversation_ids(db, sid)
                .map_err(sql_error)?
                .into_iter()
                .collect();
            ids.insert(target);
            for id in ids {
                if db.execute("UPDATE sessions SET cwd=?1,git_branch=?2,git_repo_root=?3,git_metadata_generation=coalesce(git_metadata_generation,0)+1 WHERE id=?4 AND coalesce(git_metadata_generation,0)<9223372036854775807",params![cwd,branch,root,id]).map_err(sql_error)?!=1{return Err(refuse("revision_conflict"))}
            }
            out["cwd"] = cwd.into();
            out["branch"] = json!(branch);
            out["git_repo_root"] = json!(root);
        }
        "editor_mcp" => {
            out["tools_changed"] = prepared["tools_changed"].clone();
            out["mcp_servers"] = prepared["mcp_servers"].clone();
        }
        _ => out["edit_approval_policy"] = payload["policy"].clone(),
    }
    Ok(out)
}

pub fn commit_refreshed_policy(
    tx: &Transaction<'_>,
    owner: i64,
    sid: &str,
    old: &Object,
    new: &Object,
    generation: i64,
) -> RuntimeResult<i64> {
    epoch(tx, owner)?;
    let snapshot = local_snapshot(tx, sid, true)?;
    let target = snapshot["target"]
        .as_str()
        .ok_or_else(|| refuse("not_found"))?;
    require_idle(tx, &[sid.into(), target.into()])?;
    if snapshot["receipt"]["policy"].as_object() != Some(old) || session(tx, sid)?.1 != generation {
        return Err(refuse("revision_conflict"));
    }
    Ok(commit_policy(tx, sid, &json!({"snapshot":snapshot,"policy":new}))?.1)
}

pub fn policy_picks(db: &Connection, sid: &str) -> RuntimeResult<HashSet<String>> {
    let mut found = HashSet::new();
    let mut seen = HashSet::new();
    let mut current = sid.to_owned();
    let mut before: Option<i64> = None;
    while seen.insert(current.clone()) {
        let mut q=db.prepare("SELECT DISTINCT json_extract(value,'$.result.operation') FROM state_meta
            WHERE key GLOB 'gateway.mutation.v1.*' AND json_valid(value) AND json_extract(value,'$.result.session_id')=?1
            AND json_extract(value,'$.result.operation') IN ('model','reasoning','workspace')
            AND coalesce(json_extract(value,'$.result.status'),'')!='deferred'
            AND (?2 IS NULL OR json_extract(value,'$.result.revision')<?2)").map_err(sql_error)?;
        let rows = q
            .query_map(params![current, before], |r| r.get::<_, String>(0))
            .map_err(sql_error)?;
        for r in rows {
            found.insert(r.map_err(sql_error)?);
        }
        let Some(raw) = meta(db, &format!("{POLICY_PREFIX}{current}"))? else {
            break;
        };
        if let Some(picks) = decode(&raw)?["picks"].as_array() {
            found.extend(picks.iter().filter_map(|p| p.as_str().map(str::to_owned)));
            break;
        }
        let parent=db.query_row("SELECT json_extract(value,'$.result.session_id'),json_extract(value,'$.result.revision') FROM state_meta
            WHERE key GLOB 'gateway.mutation.v1.*' AND json_valid(value) AND json_extract(value,'$.result.operation')='branch'
            AND json_extract(value,'$.result.branched_session_id')=?1",[&current],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?))).optional().map_err(sql_error)?;
        let Some((sid, rev)) = parent else {
            break;
        };
        current = sid;
        before = Some(rev);
    }
    Ok(found)
}

fn object(v: Value) -> RuntimeResult<Object> {
    v.as_object()
        .cloned()
        .ok_or_else(|| refuse("storage_unavailable"))
}
fn record(tx: &Transaction<'_>, key: &str, digest: &str, result: &Object) -> RuntimeResult<()> {
    if !key.starts_with("gateway.mutation.v1.") || digest.is_empty() {
        return Err(refuse("invalid_params"));
    }
    if tx
        .execute(
            "INSERT INTO state_meta(key,value) VALUES(?1,?2)",
            params![
                key,
                canonical_dumps(&json!({"digest":digest,"result":result}))
            ],
        )
        .map_err(sql_error)?
        != 1
    {
        return Err(refuse("storage_unavailable"));
    }
    Ok(())
}

pub fn prepare_chat_pick(
    db: &Connection,
    owner: i64,
    key: &str,
    digest: &str,
    sid: &str,
    p: &ChatPickParams,
) -> RuntimeResult<ChatPickPreparation> {
    epoch(db, owner)?;
    if let Some(v) = replay_mutation_receipt(db, key, digest)? {
        return Ok(ChatPickPreparation::Replay(object(v)?));
    }
    let (revision, generation) = session(db, sid)?;
    if revision != p.expected_revision {
        return Err(refuse("revision_conflict"));
    }
    if generation != p.expected_generation {
        return Err(refuse("stale_generation"));
    }
    Ok(ChatPickPreparation::State(SessionRuntimeState {
        revision,
        generation,
    }))
}

pub fn commit_chat_pick(
    tx: &Transaction<'_>,
    owner: i64,
    key: &str,
    digest: &str,
    sid: &str,
    p: &ChatPickParams,
    result: &Object,
) -> RuntimeResult<Object> {
    if let ChatPickPreparation::Replay(saved) = prepare_chat_pick(tx, owner, key, digest, sid, p)? {
        return Ok(saved);
    }
    let revision = p
        .expected_revision
        .checked_add(1)
        .ok_or_else(|| refuse("revision_conflict"))?;
    if tx.execute("UPDATE sessions SET runtime_revision=?1 WHERE id=?2 AND runtime_revision=?3 AND runtime_generation=?4",
        params![revision,sid,p.expected_revision,p.expected_generation]).map_err(sql_error)?!=1{return Err(refuse("revision_conflict"));}
    let mut out = result.clone();
    out.insert("revision".into(), revision.into());
    record(tx, key, digest, &out)?;
    Ok(out)
}

pub fn deferred_pick(db: &Connection, sid: &str) -> RuntimeResult<Option<StoredDeferredPick>> {
    let Some(stored) = meta(db, &format!("{DEFERRED_PICK_PREFIX}{sid}"))? else {
        return Ok(None);
    };
    Ok(Some(StoredDeferredPick {
        pick: object(decode(&stored)?)?,
        stored,
    }))
}

pub fn defer_pick(
    tx: &Transaction<'_>,
    owner: i64,
    key: &str,
    digest: &str,
    sid: &str,
    p: &DeferredPick,
) -> RuntimeResult<Object> {
    let operation = p.operation.as_str();
    let payload = Value::Object(p.payload.clone());
    parse_mutation(operation, &payload)?;
    text(&p.principal_id)?;
    text(&p.request_id)?;
    epoch(tx, owner)?;
    if let Some(v) = replay_mutation_receipt(tx, key, digest)? {
        return object(v);
    }
    let (revision, generation) = session(tx, sid)?;
    let mut current = Value::Object(deferred_pick(tx, sid)?.map(|v| v.pick).unwrap_or_default());
    // The public request id can already occupy the whole receipt key budget.
    let app: String = tx
        .query_row(
            "SELECT 'deferred-pick:' || lower(hex(randomblob(16)))",
            [],
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    let mut pick = json!({"principal_id":p.principal_id,"request_id":p.request_id,"payload":payload,"application_id":app});
    let mut result = json!({"session_id":sid,"operation":operation,"status":"deferred","revision":revision,"execution_generation":generation});
    if operation == "reasoning" {
        if let Some(m) = current.get_mut("payload").and_then(Value::as_object_mut) {
            m.remove("reasoning");
        }
        current["reasoning"] = pick;
        result["effort"] = payload["effort"].clone();
    } else {
        if payload.get("reasoning").is_none() && !current["reasoning"].is_null() {
            pick["reasoning"] = current["reasoning"].clone();
        }
        current = pick;
        result["model"] = p
            .shown
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(Value::from)
            .unwrap_or_else(|| payload["model"].clone());
    }
    put(
        tx,
        &format!("{DEFERRED_PICK_PREFIX}{sid}"),
        &canonical_dumps(&current),
    )?;
    if tx.changes() != 1 {
        return Err(refuse("storage_unavailable"));
    }
    let out = object(result)?;
    record(tx, key, digest, &out)?;
    Ok(out)
}

pub fn replace_deferred_pick(
    db: &Connection,
    sid: &str,
    stored: &str,
    pick: &Object,
) -> RuntimeResult<String> {
    let encoded = canonical_dumps(&Value::Object(pick.clone()));
    if db
        .execute(
            "UPDATE state_meta SET value=?1 WHERE key=?2 AND value=?3",
            params![encoded, format!("{DEFERRED_PICK_PREFIX}{sid}"), stored],
        )
        .map_err(sql_error)?
        != 1
    {
        return Err(refuse("revision_conflict"));
    }
    Ok(encoded)
}

pub fn forget_deferred_pick(db: &Connection, sid: &str, stored: &str) -> RuntimeResult<()> {
    db.execute(
        "DELETE FROM state_meta WHERE key=?1 AND value=?2",
        params![format!("{DEFERRED_PICK_PREFIX}{sid}"), stored],
    )
    .map_err(sql_error)?;
    Ok(())
}

pub fn mark_deferred_pick_asked(
    db: &Connection,
    sid: &str,
    stored: &str,
    confirm: &str,
) -> RuntimeResult<()> {
    let mut pick = object(decode(stored)?)?;
    pick.insert("awaiting_confirm".into(), confirm.into());
    replace_deferred_pick(db, sid, stored, &pick).map(|_| ())
}
