//! Retired session IDs are durable generation fences, even after deletion.
use super::{
    _runtime::{meta, refuse, sql_error, text, RuntimeResult},
    _runtime_guards::{delete_targets, require_idle},
};
use crate::persistence::{
    authority::{
        bindings::{api_generation_id, generation_request_id, local_session_id, room_session_id},
        runtime::{
            mutation_receipt_key, GenerationChain, GenerationPick, GenerationRow, PinnedIdentity,
        },
    },
    sqlite::conversation::_store::{
        local::retire_local_receipts,
        prompt_refs::PROMPT_UNREFERENCED_SQL,
        retirement::{retired_in, RETIRED_PREFIX},
        terminal::identity_key,
    },
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};
use std::collections::HashSet;

pub fn retired_session(db: &Connection, sid: &str) -> RuntimeResult<bool> {
    retired_in(db, text(sid)?).map_err(sql_error)
}

pub fn derive(chain: &GenerationChain, n: i64) -> String {
    match chain {
        GenerationChain::ApiGenerations(a) => api_generation_id(&a.session_id, n),
        GenerationChain::RoomGenerations(r) => {
            room_session_id(r.identity.each_ref().map(String::as_str), n)
        }
        GenerationChain::LocalGenerations(l) => local_session_id(
            &l.profile_id,
            &l.principal_id,
            &generation_request_id(&l.base_request_id, n),
        ),
    }
    .0
}

pub fn first_generation(
    db: &Connection,
    chain: &GenerationChain,
    pinned: Option<&PinnedIdentity>,
    start: i64,
) -> RuntimeResult<GenerationPick> {
    if start < 0 {
        return Err(refuse("invalid_params"));
    }
    let mut generation = start;
    loop {
        let sid = derive(chain, generation);
        if !retired_session(db, &sid)? {
            let row = db
                .query_row(
                    "SELECT title,source,archived FROM sessions WHERE id=?1",
                    [&sid],
                    |r| {
                        Ok(GenerationRow {
                            title: r.get(0)?,
                            source: r.get(1)?,
                            archived: r.get::<_, i64>(2)? != 0,
                        })
                    },
                )
                .optional()
                .map_err(sql_error)?;
            return Ok(GenerationPick {
                session_id: sid,
                generation,
                row,
            });
        }
        if let Some(p) = pinned {
            if meta(db, &identity_key(&p.principal_id, &sid, &p.request_id))?.is_some() {
                return Ok(GenerationPick {
                    session_id: sid,
                    generation,
                    row: None,
                });
            }
        }
        generation = generation
            .checked_add(1)
            .ok_or_else(|| refuse("stale_generation"))?;
    }
}

pub fn keep_passed_fences(
    tx: &Transaction<'_>,
    chain: &GenerationChain,
    sid: &str,
) -> RuntimeResult<bool> {
    let mut n = 0i64;
    let mut prior = Vec::new();
    loop {
        let old = derive(chain, n);
        if old == sid {
            break;
        }
        if !retired_session(tx, &old)? {
            return Ok(false);
        }
        prior.push(format!("{RETIRED_PREFIX}{old}"));
        n = n.checked_add(1).ok_or_else(|| refuse("stale_generation"))?;
    }
    for key in prior {
        tx.execute("UPDATE state_meta SET value=json_remove(value,'$.expires') WHERE key=?1 AND json_valid(value)",[key]).map_err(sql_error)?;
    }
    Ok(true)
}

pub fn has_mutation_receipt(
    db: &Connection,
    principal: &str,
    sid: &str,
    request: &str,
) -> RuntimeResult<bool> {
    let (key, _) = mutation_receipt_key(
        text(principal)?,
        text(sid)?,
        text(request)?,
        "model",
        &Default::default(),
        Some(0),
        None,
    );
    Ok(meta(db, &key)?.is_some())
}

pub fn expiring_retirements(db: &Connection, ids: &[String]) -> RuntimeResult<HashSet<String>> {
    let mut q=db.prepare("SELECT substr(key,?1) FROM state_meta WHERE key IN (SELECT ?2||value FROM json_each(?3))
        AND CASE WHEN json_valid(value) THEN json_extract(value,'$.expires') ELSE 0 END").map_err(sql_error)?;
    let rows = q
        .query_map(
            params![
                RETIRED_PREFIX.len() + 1,
                RETIRED_PREFIX,
                json!(ids).to_string()
            ],
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    rows.collect::<rusqlite::Result<HashSet<_>>>()
        .map_err(sql_error)
}

/// The host must first archive terminal worker and admission receipts, detach media
/// and install durable tombstones. A missing fence aborts the transaction.
pub fn delete_in_transaction(
    tx: &Transaction<'_>,
    sid: &str,
    keep_pinned: bool,
    same_owner: &dyn Fn(&str, &str) -> bool,
    retire: impl FnOnce(&Transaction<'_>, &[String]) -> RuntimeResult<()>,
) -> RuntimeResult<Value> {
    let targets = delete_targets(tx, sid, same_owner)?;
    let ids = json!(targets).to_string();
    if keep_pinned && tx.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE pinned=1 AND id IN (SELECT value FROM json_each(?1)))",
        [&ids],|r|r.get::<_,bool>(0)).map_err(sql_error)?{return Err(crate::persistence::core::errors::AuthorityRefusal::with_context("session_pinned",Some("session_id"),Some("the delete would remove a pinned chat")).into());}
    require_idle(tx, &targets)?;
    retire(tx, &targets)?;
    for key in &targets {
        if !retired_session(tx, key)? {
            return Err(refuse("storage_unavailable"));
        }
    }
    retire_local_receipts(tx, &targets).map_err(sql_error)?;
    tx.execute(
        "DELETE FROM compression_locks WHERE session_id IN (SELECT value FROM json_each(?))",
        [&ids],
    )
    .map_err(sql_error)?;
    tx.execute(
        "DELETE FROM session_turn_leases WHERE conversation_id IN (SELECT value FROM json_each(?))",
        [&ids],
    )
    .map_err(sql_error)?;
    tx.execute("INSERT INTO conversation_generations(source,session_key,generation)
        SELECT trim(source),trim(session_key),count(*) FROM sessions WHERE id IN (SELECT value FROM json_each(?))
        AND trim(source)<>'' AND trim(session_key)<>'' GROUP BY trim(source),trim(session_key)
        ON CONFLICT(source,session_key) DO UPDATE SET generation=generation+excluded.generation",[&ids]).map_err(sql_error)?;
    let archive:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='messages_compaction_archive')",[],|r|r.get(0)).map_err(sql_error)?;
    if archive {
        tx.execute("DELETE FROM messages_compaction_archive WHERE session_id IN (SELECT value FROM json_each(?))",[&ids]).map_err(sql_error)?;
    }
    tx.execute("UPDATE sessions SET parent_session_id=NULL,runtime_revision=runtime_revision+1 WHERE parent_session_id IN (SELECT value FROM json_each(?1))",[&ids]).map_err(sql_error)?;
    tx.execute(
        "DELETE FROM messages WHERE session_id IN (SELECT value FROM json_each(?1))",
        [&ids],
    )
    .map_err(sql_error)?;
    if tx
        .execute(
            "DELETE FROM sessions WHERE id IN (SELECT value FROM json_each(?1))",
            [&ids],
        )
        .map_err(sql_error)?
        != targets.len()
    {
        return Err(refuse("storage_unavailable"));
    }
    tx.execute(
        &format!("DELETE FROM system_prompts AS p WHERE {PROMPT_UNREFERENCED_SQL}"),
        [],
    )
    .map_err(sql_error)?;
    Ok(json!({"deleted_ids":targets}))
}

/// Used from a fenced writer transaction after checking the caller's revision.
pub fn delete_stored_session(
    tx: &Transaction<'_>,
    sid: &str,
    keep_pinned: bool,
    same_owner: &dyn Fn(&str, &str) -> bool,
    media_root: Option<&std::path::Path>,
) -> RuntimeResult<Value> {
    use crate::persistence::sqlite::conversation::_store::retirement::retire_sessions;
    delete_in_transaction(tx, sid, keep_pinned, same_owner, |tx, ids| {
        retire_sessions(tx, ids, media_root).map_err(sql_error)
    })
}
