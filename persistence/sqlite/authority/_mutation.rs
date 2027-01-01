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
        core::CANONICAL_BOT_CHAT_TITLE,
        local::POLICY_PREFIX,
        local_lineage::validate_local_lineage,
        model_config::compression_tip_on,
        mutation_transcript::rewind_with_handoff,
        sessions::lineage,
        sql_common::resume_lineage_ids,
        sql_common::RECOVERABLE_END_REASONS,
        titles,
        uid_projection::{active, id, stored_rows},
    },
};
use crate::{
    persistence::{authority::runtime::COMPACTED_TARGET_DETAIL, core::errors::AuthorityRefusal},
    session_rules::turns::{split_user_originated_turn, typed_prompt_content},
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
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
    mutate_with_retirement(
        db,
        epoch,
        principal,
        sid,
        request,
        expected_revision,
        command,
        expected_generation,
        None,
    )
}

/// Ownership and the media directory come from the host, never the wire payload.
pub(crate) struct DeleteScope<'a> {
    pub same_owner: &'a dyn Fn(&str, &str) -> bool,
    pub media_root: Option<&'a std::path::Path>,
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn mutate_with_retirement(
    db: &mut Connection,
    epoch: u64,
    principal: &str,
    sid: &str,
    request: &str,
    expected_revision: i64,
    command: &Value,
    expected_generation: Option<i64>,
    scope: Option<DeleteScope<'_>>,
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
                affected = lineage(tx, sid).map_err(sql_error)?;
                metadata(tx, sid, &mut affected, &payload)?
            }
            "rewind" => {
                require_idle(tx, &affected)?;
                rewind(tx, sid, &target, &payload)?
            }
            "compress" => _mutation_publish::compress_in_transaction(tx, sid, prepared)?,
            "branch" => {
                affected.truncate(1);
                _mutation_publish::branch_in_transaction(tx, sid, &payload, prepared)?
            }
            "delete" => {
                let scope = scope
                    .as_ref()
                    .ok_or_else(|| refuse("runtime_coordination_required"))?;
                let owner =
                    crate::persistence::sqlite::conversation::_store::local::local_lineage_owner(
                        tx, sid,
                    )
                    .map_err(sql_error)?;
                if owner != sid {
                    let saved = _runtime::meta(tx, &format!("{POLICY_PREFIX}{owner}"))?
                        .ok_or_else(|| refuse("storage_unavailable"))?;
                    if _runtime::decode(&saved)?["principal_id"] != principal {
                        return Err(refuse("permission_denied"));
                    }
                }
                affected.clear();
                super::_runtime_retirement::delete_stored_session(
                    tx,
                    sid,
                    payload["keep_pinned"] == true,
                    scope.same_owner,
                    scope.media_root,
                )?
            }
            "reset" => {
                // Target advancement also serves the binding API and owns the logical revision.
                affected.clear();
                _mutation_publish::reset_in_transaction(tx, sid)?
            }
            "model" | "reasoning" | "workspace" | "editor_mcp" | "edit_policy" => {
                _runtime_picks::policy_in_transaction(tx, sid, op, &payload, prepared)?
            }
            _ => return Err(refuse("runtime_coordination_required")),
        };
        affected.sort();
        affected.dedup();
        for id in &affected {
            if tx
                .execute(
                    "UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id=?",
                    [id],
                )
                .map_err(sql_error)?
                != 1
            {
                return Err(refuse("revision_conflict"));
            }
        }
        let (updated, current) = if op == "delete" {
            (
                rev.checked_add(1)
                    .ok_or_else(|| refuse("revision_conflict"))?,
                generation,
            )
        } else {
            _runtime::session(tx, sid)?
        };
        result["session_id"] = json!(sid);
        result["revision"] = json!(updated);
        result["execution_generation"] = json!(current);
        result["operation"] = json!(op);
        let gone = if op == "delete" {
            json!({"session_ids":result["deleted_ids"],"reason":"delete"})
        } else if !archived && payload["archived"] == true {
            json!({"session_ids":affected,"reason":"archive"})
        } else {
            Value::Null
        };
        save_result(tx, &key, &digest, result, gone)
    })
}

fn save_result(
    tx: &Transaction<'_>,
    key: &str,
    digest: &str,
    result: Value,
    gone: Value,
) -> RuntimeResult<Value> {
    if tx
        .execute(
            "INSERT INTO state_meta(key,value) VALUES(?,?)",
            params![key, json!({"digest":digest,"result":result}).to_string()],
        )
        .map_err(sql_error)?
        != 1
    {
        return Err(refuse("storage_unavailable"));
    }
    Ok(json!({"result":result,"replayed":false,"gone":gone}))
}

fn metadata(
    tx: &Transaction<'_>,
    sid: &str,
    ids: &mut Vec<String>,
    payload: &Value,
) -> RuntimeResult<Value> {
    let mut result = json!({});
    let voice = payload["voice_chat"] == true;
    let mut freed = None;
    for (key, v) in payload
        .as_object()
        .ok_or_else(|| refuse("invalid_params"))?
    {
        match key.as_str() {
            "voice_chat" if voice => {
                let tip = compression_tip_on(tx, sid).map_err(sql_error)?;
                if tx.execute("UPDATE sessions SET model_config=json_set(coalesce(nullif(model_config,''),'{}'),'$._voice_chat',json('true')) WHERE id=?",[tip]).map_err(sql_error)?!=1{return Err(refuse("revision_conflict"))}
            }
            "title" => {
                let tip = compression_tip_on(tx, sid).map_err(sql_error)?;
                let name =
                    titles::sanitize_title(v.as_str()).map_err(|_| refuse("invalid_params"))?;
                if !voice
                    || titles::get_session_title(tx, &tip)
                        .map_err(sql_error)?
                        .is_none()
                {
                    freed = tx
                        .query_row(
                            "SELECT id FROM sessions WHERE title=? AND id<>?",
                            params![name, tip],
                            |r| r.get::<_, String>(0),
                        )
                        .optional()
                        .map_err(sql_error)?;
                    let written = match titles::set_in_transaction(
                        tx,
                        &tip,
                        name.as_deref(),
                        if voice { "derived" } else { "user" },
                    ) {
                        Err(rusqlite::Error::InvalidParameterName(_)) if voice => {
                            freed = None;
                            let next = titles::get_next_title_in_lineage(
                                tx,
                                name.as_deref().unwrap_or_default(),
                            )
                            .map_err(sql_error)?;
                            titles::set_in_transaction(tx, &tip, Some(&next), "derived")
                                .map_err(sql_error)?
                        }
                        Err(
                            rusqlite::Error::InvalidParameterName(_)
                            | rusqlite::Error::InvalidQuery,
                        ) => return Err(refuse("invalid_params")),
                        other => other.map_err(sql_error)?,
                    };
                    if !written {
                        return Err(refuse("revision_conflict"));
                    }
                    if name.is_none() {
                        for id in ids.iter().filter(|id| **id != tip) {
                            if !titles::set_in_transaction(tx, id, None, "user")
                                .map_err(sql_error)?
                            {
                                return Err(refuse("revision_conflict"));
                            }
                        }
                    }
                }
                result[key] = json!(titles::get_session_title(tx, &tip).map_err(sql_error)?);
            }
            "project_membership" => {
                let member = parse_project_membership(v)?;
                for id in ids.iter() {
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
                for id in ids.iter() {
                    tx.execute(statement, params![flag, id])
                        .map_err(sql_error)?;
                }
                result[key] = json!(flag);
            }
            _ => return Err(refuse("runtime_coordination_required")),
        }
    }
    if payload["archived"] == true {
        let segments = json!(ids).to_string();
        let held=tx.execute("UPDATE sessions SET title=NULL,title_source=NULL WHERE title=? AND id IN (SELECT value FROM json_each(?))",params![CANONICAL_BOT_CHAT_TITLE,segments]).map_err(sql_error)?;
        if held > 0 {
            tx.execute("UPDATE sessions SET hidden=0,end_reason=CASE WHEN end_reason IN (SELECT value FROM json_each(?)) THEN NULL ELSE end_reason END WHERE id IN (SELECT value FROM json_each(?))",params![json!(RECOVERABLE_END_REASONS).to_string(),segments]).map_err(sql_error)?;
        }
    }
    ids.extend(freed);
    Ok(result)
}

fn rewind(tx: &Transaction<'_>, sid: &str, target: &str, payload: &Value) -> RuntimeResult<Value> {
    let rid = payload["target_message_id"]
        .as_i64()
        .ok_or_else(|| refuse("invalid_params"))?;
    let rows = stored_rows(tx, target).map_err(sql_error)?;
    let ids: Vec<_> = rows.iter().filter(|r| active(r)).filter_map(id).collect();
    let unavailable = |compacted: bool| {
        AuthorityRefusal::with_context(
            "invalid_params",
            Some("target_message_id"),
            Some(if compacted {
                COMPACTED_TARGET_DETAIL
            } else {
                "target user message is no longer in session history"
            }),
        )
    };
    let Some(row) = rows
        .iter()
        .find(|r| active(r) && id(r) == Some(rid) && r["role"] == "user")
    else {
        let lineage = resume_lineage_ids(tx, target).map_err(sql_error)?;
        let compacted:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE rowid=? AND session_id IN (SELECT value FROM json_each(?))
        AND json_extract(body,'$.role')='user' AND (json_extract(body,'$.compacted')=1 OR (session_id<>? AND coalesce(json_extract(body,'$.active'),1)=1)))",
            params![rid,json!(lineage).to_string(),target],|r|r.get(0)).map_err(sql_error)?;
        return Err(unavailable(compacted).into());
    };
    let (handoff, live) = split_user_originated_turn(row);
    let mut message = live.ok_or_else(|| unavailable(false))?;
    if payload["preserve_compaction_handoff"] == true && handoff.is_none() {
        return Err(unavailable(false).into());
    }
    message["content"] = typed_prompt_content(&message["content"], row);
    message["id"] = json!(rid);
    message.as_object_mut().unwrap().retain(|key, _| {
        !key.starts_with('_')
            && !matches!(
                key.as_str(),
                "display_identity" | "display_order" | "active" | "compacted"
            )
    });
    let rev = tx
        .query_row("SELECT revision FROM sessions WHERE id=?", [target], |r| {
            r.get(0)
        })
        .map_err(sql_error)?;
    let (removed, replacement) = rewind_with_handoff(
        tx,
        target,
        rid,
        &ids,
        &row["content"],
        rev,
        handoff.as_ref(),
    )
    .map_err(sql_error)?;
    let head = replacement.or_else(|| ids[..ids.len() - removed.len()].last().copied());
    if tx
        .execute(
            "UPDATE sessions SET runtime_generation=runtime_generation+1 WHERE id=?",
            [sid],
        )
        .map_err(sql_error)?
        != 1
    {
        return Err(refuse("revision_conflict"));
    }
    Ok(
        json!({"rewound_count":removed.len(),"target_message":message,"new_head_id":head,"replacement_message_id":replacement}),
    )
}

use super::_binding_history::{history_binding, import_history_control, rule};
use crate::persistence::{
    authority::{
        runtime::{ImportControl, MutationCommand},
        vocabulary::OwnerRule,
    },
    housekeeping::maintenance::IMPORT_MAX_SESSIONS,
    sqlite::{
        conversation::_store::retirement::retired_in, housekeeping::_portability as transfer,
    },
};
use std::collections::{BTreeMap, BTreeSet};

/// Import claims must cover exactly the normalized rows. No receipt or binding can
/// turn an ordinary mutation into a creation operation.
#[allow(clippy::too_many_arguments)]
pub(super) fn import_mutation(
    db: &mut Connection,
    epoch: u64,
    principal: &str,
    sid: &str,
    request: &str,
    revision: i64,
    command: &MutationCommand,
    generation: Option<i64>,
    control: &ImportControl,
    owner: Option<&OwnerRule>,
    projects: &BTreeSet<String>,
) -> RuntimeResult<Value> {
    let invalid = || refuse("invalid_params");
    for value in [principal, sid, request] {
        _runtime::text(value)?;
    }
    let actor = &control.actor;
    if !actor.may_create
        || actor.subject != principal
        || actor.profile_id.trim().is_empty()
        || principal.trim().is_empty()
    {
        return Err(refuse("permission_denied"));
    }
    let MutationCommand::Import(batch) = command else {
        return Err(invalid());
    };
    if revision < 0
        || generation.is_some_and(|n| n < 0)
        || batch.sessions.is_empty()
        || batch.sessions.len() > IMPORT_MAX_SESSIONS
    {
        return Err(invalid());
    }
    let (key, digest) = mutation_receipt_key(
        principal,
        sid,
        request,
        "import",
        &command.payload(),
        Some(revision),
        generation,
    );
    let (rows, errors) = crate::session_rules::imports::validate_import_payload(&batch.sessions);
    if !errors.is_empty()
        || rows[0]["session"]["id"] != sid
        || rows
            .iter()
            .map(|r| r["session"]["id"].as_str())
            .ne(control.session_ids.iter().map(|id| Some(id.as_str())))
    {
        return Err(invalid());
    }
    let scope = transfer::ImportScope {
        profile: &actor.profile_id,
        epoch: Some(epoch),
        active_projects: projects,
    };
    _runtime::write(db, |tx| {
        _runtime::epoch(tx, epoch)?;
        if let Some(result) = _runtime::replay_mutation_receipt(tx, &key, &digest)? {
            return Ok(json!({"result":result,"replayed":true,"gone":null}));
        }
        let current = tx
            .query_row(
                "SELECT runtime_revision,runtime_generation FROM sessions WHERE id=?",
                [sid],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()
            .map_err(sql_error)?;
        if current.map_or(0, |c| c.0) != revision {
            return Err(refuse("revision_conflict"));
        }
        if generation.is_some() && current.map(|c| c.1) != generation {
            return Err(refuse("stale_generation"));
        }
        for id in &control.session_ids {
            if retired_in(tx, id).map_err(sql_error)? {
                return Err(AuthorityRefusal::with_context(
                    "admission_conflict",
                    Some("sessions"),
                    Some(&format!(
                        "session {id} was deleted here; a deleted session is not restored"
                    )),
                )
                .into());
            }
        }
        transfer::ensure_import_schema(tx)?;
        import_history_control(tx, scope.profile, principal, &control.session_ids)?;
        let mut imported = Vec::new();
        let mut skipped = Vec::new();
        let mut parents = BTreeMap::new();
        for (mut row, id) in rows.into_iter().zip(&control.session_ids) {
            if tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
                    [id],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sql_error)?
            {
                skipped.push(id);
                continue;
            }
            let mut raw = row["session"].take();
            if let Some(parent) = raw["parent_session_id"].as_str().filter(|s| !s.is_empty()) {
                parents.insert(id.clone(), parent.to_owned());
            }
            if let Some(cfg) = raw["model_config"].as_str() {
                raw["model_config"] = serde_json::from_str(cfg).map_err(|_| invalid())?;
            }
            raw["messages"] = row["messages"].take();
            for msg in raw["messages"].as_array_mut().ok_or_else(invalid)? {
                transfer::sanitize_message(msg);
            }
            transfer::insert(tx, &raw, &scope)?;
            if tx
                .execute(
                    "UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id=?",
                    [id],
                )
                .map_err(sql_error)?
                != 1
            {
                return Err(refuse("revision_conflict"));
            }
            imported.push(id);
        }
        let detached = attach_imports(tx, &imported, parents, scope.profile, owner)?;
        let (rev, execution) = _runtime::session(tx, sid)?;
        let result = json!({"session_id":sid,"revision":rev,"execution_generation":execution,"operation":"import",
         "ok":true,"imported":imported.len(),"skipped":skipped.len(),"imported_ids":imported,"skipped_ids":skipped,"detached":detached,"errors":[]});
        save_result(tx, &key, &digest, result, Value::Null)
    })
}

fn attach_imports(
    tx: &Transaction<'_>,
    fresh: &[&String],
    mut links: BTreeMap<String, String>,
    profile: &str,
    owner: Option<&OwnerRule>,
) -> RuntimeResult<usize> {
    let policy = owner.map(rule);
    let total = links.len();
    // Remove foreign links before walking the proposed graph. A skipped row
    // belongs to the pre-existing graph, even when it appeared in this batch.
    for child in fresh {
        if let Some(parent) = links.get(*child) {
            if !fresh.contains(&parent) {
                let saved = history_binding(tx, parent)?;
                if saved.is_none()
                    || !crate::session_rules::legacy_local::bindings_agree(
                        saved.as_deref(),
                        history_binding(tx, child)?.as_deref(),
                        policy.as_ref(),
                    )
                {
                    links.remove(*child);
                }
            }
        }
    }
    for child in fresh {
        if let Some(parent) = links.get(*child) {
            if transfer::can_attach(tx, child, parent, &links, profile)? {
                if tx
                    .execute(
                        "UPDATE sessions SET parent_session_id=? WHERE id=?",
                        params![parent, child],
                    )
                    .map_err(sql_error)?
                    != 1
                {
                    return Err(refuse("revision_conflict"));
                }
            } else {
                links.remove(*child);
            }
        }
    }
    Ok(total - links.len())
}
