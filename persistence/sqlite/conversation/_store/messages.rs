//! In-place compaction of Amateras transcripts. Archived generations are
//! separate from the contiguous session_id/seq rows read by ordinary resume.
use super::compression::{clock, db_error, require_lease, CompressionStore};
use crate::agent::compaction::{
    conversation_compression_archive::{
        held_message, ArchiveWriter, Compaction, HeldMessage, RowStamp,
    },
    conversation_compression_watermark::History,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub(super) fn validate(rows: &[Value]) -> Result<(), String> {
    if rows.is_empty()
        || rows.iter().any(|m| {
            !matches!(m["role"].as_str(), Some("user" | "assistant" | "tool"))
                || m["_projected_orphan"] == true
        })
    {
        return Err("Empty or invalid compression handoff".into());
    }
    Ok(())
}

pub(super) fn active_rows(
    db: &Connection,
    sid: &str,
    expected: usize,
) -> Result<Vec<(i64, Value)>, String> {
    let mut query = db
        .prepare("SELECT rowid,seq,body FROM messages WHERE session_id=?1 ORDER BY seq")
        .map_err(db_error)?;
    let mut rows = query.query([sid]).map_err(db_error)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(db_error)? {
        let id: i64 = row.get(0).map_err(db_error)?;
        let seq: usize = row.get(1).map_err(db_error)?;
        let body: String = row.get(2).map_err(db_error)?;
        let m: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        if id <= 0
            || seq != out.len()
            || !matches!(m["role"].as_str(), Some("user" | "assistant" | "tool"))
        {
            return Err("Invalid stored transcript".into());
        }
        out.push((id, m));
    }
    if out.len() != expected {
        return Err("Incomplete stored transcript".into());
    }
    Ok(out)
}

fn revision_and_count(db: &Connection, sid: &str) -> Result<(i64, usize), String> {
    db.query_row(
        "SELECT revision,row_count FROM sessions
        WHERE id=?1 AND ended_at IS NULL AND archived=0",
        [sid],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .map_err(db_error)
}

/// Caller holds an IMMEDIATE transaction. Preserve the prior generation before
/// removing any live row. Allocate fresh row IDs while all old IDs still exist.
fn replace_active(
    tx: &rusqlite::Transaction<'_>,
    sid: &str,
    revision: i64,
    holder: &str,
    count: usize,
    after: &[Value],
) -> Result<(i64, Vec<RowStamp>), String> {
    validate(after)?;
    let next = revision
        .checked_add(1)
        .ok_or("Session revision exhausted")?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS messages_compaction_archive(
        session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
        revision INTEGER NOT NULL, seq INTEGER NOT NULL, original_row_id INTEGER NOT NULL,
        body TEXT NOT NULL, archived_at REAL NOT NULL, PRIMARY KEY(session_id,revision,seq))",
    )
    .map_err(db_error)?;
    let copied = tx
        .execute(
            "INSERT INTO messages_compaction_archive
        (session_id,revision,seq,original_row_id,body,archived_at)
        SELECT session_id,?2,seq,rowid,body,?3 FROM messages WHERE session_id=?1",
            params![sid, revision, clock()?],
        )
        .map_err(db_error)?;
    if copied != count {
        return Err("Transcript changed before archive".into());
    }
    let mut stamps = Vec::with_capacity(after.len());
    {
        let mut insert = tx
            .prepare("INSERT INTO messages(session_id,seq,body) VALUES(?1,?2,?3)")
            .map_err(db_error)?;
        for (seq, m) in after.iter().enumerate() {
            // A disjoint staging range avoids a unique-key collision and keeps
            // old row IDs unavailable for reuse while allocating replacements.
            let temp = -(i64::try_from(seq).map_err(|e| e.to_string())?) - 1;
            if insert
                .execute(params![sid, temp, m.to_string()])
                .map_err(db_error)?
                != 1
            {
                return Err("Replacement message was not inserted".into());
            }
            stamps.push(RowStamp {
                id: tx.last_insert_rowid(),
                message_uid: m["message_uid"].as_str().map(str::to_owned),
                timestamp: m["timestamp"].clone(),
                ..Default::default()
            });
        }
    }
    let removed = tx
        .execute("DELETE FROM messages WHERE session_id=?1 AND seq>=0", [sid])
        .map_err(db_error)?;
    let written = tx
        .execute(
            "UPDATE messages SET seq=-seq-1 WHERE session_id=?1 AND seq<0",
            [sid],
        )
        .map_err(db_error)?;
    if removed != count || written != after.len() {
        return Err("Incomplete transcript replacement".into());
    }
    let changed = tx.execute("UPDATE sessions SET row_count=?1, revision=?2, updated_at=CAST(?3 AS INTEGER),
        last_activity_at=?3 WHERE id=?4 AND revision=?5 AND row_count=?6 AND archived=0 AND ended_at IS NULL",
        params![after.len(),next,clock()?,sid,revision,count]).map_err(db_error)?;
    if changed != 1 {
        return Err("Session changed concurrently".into());
    }
    require_lease(tx, sid, holder)?;
    Ok((next, stamps))
}

/// Strict revision and transcript CAS for the synchronous local session.
pub fn commit_in_place(
    db: &mut Connection,
    sid: &str,
    revision: i64,
    holder: &str,
    before: &[Value],
    after: &[Value],
) -> Result<i64, String> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db_error)?;
    require_lease(&tx, sid, holder)?;
    let (stored, count) = revision_and_count(&tx, sid)?;
    if stored != revision || count != before.len() {
        return Err("Session changed concurrently".into());
    }
    let rows = active_rows(&tx, sid, count)?;
    if !rows.iter().map(|(_, m)| m).eq(before.iter()) {
        return Err("Held transcript was rewritten before compression".into());
    }
    let (next, _) = replace_active(&tx, sid, revision, holder, count, after)?;
    tx.commit().map_err(db_error)?;
    Ok(next)
}

fn matches_held(held: &HeldMessage, row: &Value) -> bool {
    if let Some(snapshot) = &held.db_row_snapshot {
        return row["_db_row_snapshot"].as_str() == Some(snapshot.as_str());
    }
    let msg = held_message(row);
    held.role == msg.role
        && held.content == msg.content
        && held.tool_call_id == msg.tool_call_id
        && held.tool_calls == msg.tool_calls
        && held
            .message_uid
            .as_ref()
            .is_none_or(|uid| msg.message_uid.as_ref() == Some(uid))
}

impl History for CompressionStore<'_> {
    fn message_role(&self, sid: &str, id: i64) -> Result<Option<String>, String> {
        let raw: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM messages WHERE session_id=?1 AND rowid=?2",
                params![sid, id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(body) = raw else { return Ok(None) };
        let row: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        Ok(row["role"].as_str().map(str::to_owned))
    }

    fn rewritten_held_row_ids(&self, sid: &str, held: &[HeldMessage]) -> Result<Vec<i64>, String> {
        let tx = self.db.unchecked_transaction().map_err(db_error)?;
        let mut changed = Vec::new();
        {
            let mut stmt = tx
                .prepare("SELECT body FROM messages WHERE session_id=?1 AND rowid=?2")
                .map_err(db_error)?;
            for msg in held {
                let Some(id) = msg.row_id else { continue };
                let body: Option<String> = stmt
                    .query_row(params![sid, id], |row| row.get(0))
                    .optional()
                    .map_err(db_error)?;
                if let Some(body) = body {
                    let row: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
                    if !matches_held(msg, &row) {
                        changed.push(id);
                    }
                }
            }
        }
        tx.commit().map_err(db_error)?;
        Ok(changed)
    }

    fn active_message_ids(&self, sid: &str) -> Result<HashSet<i64>, String> {
        let mut stmt = self
            .db
            .prepare("SELECT rowid FROM messages WHERE session_id=?1")
            .map_err(db_error)?;
        let rows = stmt.query_map([sid], |row| row.get(0)).map_err(db_error)?;
        rows.collect::<rusqlite::Result<HashSet<_>>>()
            .map_err(db_error)
    }

    fn read_transcript(&self, sid: &str) -> Result<Vec<Value>, String> {
        let tx = self.db.unchecked_transaction().map_err(db_error)?;
        let count = tx
            .query_row("SELECT row_count FROM sessions WHERE id=?1", [sid], |r| {
                r.get(0)
            })
            .map_err(db_error)?;
        let rows = active_rows(&tx, sid, count)?;
        tx.commit().map_err(db_error)?;
        Ok(rows
            .into_iter()
            .map(|(id, mut row)| {
                row["id"] = id.into();
                if row["_compressed_summary"] == true {
                    row["compressed_summary"] = true.into();
                }
                row
            })
            .collect())
    }
}

impl ArchiveWriter for CompressionStore<'_> {
    fn compact(&mut self, request: &mut Compaction) -> Result<Option<Vec<RowStamp>>, String> {
        let sid = request.session_id.as_str();
        let options = &request.options;
        let holder = options
            .lock_holder
            .as_deref()
            .ok_or("Missing compression lease")?;
        let tx = rusqlite::Transaction::new_unchecked(self.db, TransactionBehavior::Immediate)
            .map_err(db_error)?;
        require_lease(&tx, sid, holder)?;
        let (revision, count) = revision_and_count(&tx, sid)?;
        let rows = active_rows(&tx, sid, count)?;
        let by_id: HashMap<_, _> = rows.iter().map(|(id, m)| (*id, m)).collect();
        for m in request.held_for_cas.iter().flatten() {
            if let Some(id) = m.row_id {
                if !by_id.get(&id).is_some_and(|row| matches_held(m, row)) {
                    return Err("Held row was changed before compaction".into());
                }
            }
        }
        let mut covered = HashSet::new();
        if let Some(proof) = &options.coverage {
            for &id in &proof.covered_ids {
                if !by_id.contains_key(&id) {
                    return Err("Covered row no longer active".into());
                }
                covered.insert(id);
            }
            for held in &request.unresolved {
                let mut matches = rows
                    .iter()
                    .filter(|(id, row)| !covered.contains(id) && matches_held(held, row));
                if let Some((id, _)) = matches.next() {
                    if matches.next().is_some() {
                        return Err("Ambiguous held row".into());
                    }
                    covered.insert(*id);
                } else if held.persisted {
                    return Err("Cannot prove coverage of held row".into());
                }
            }
        } else {
            covered.extend(
                rows.iter()
                    .filter(|(id, _)| options.watermark.is_none_or(|limit| *id <= limit))
                    .map(|(id, _)| *id),
            );
        }
        validate(&request.replacements)?;
        let mut after = request.replacements.clone();
        for (id, row) in &rows {
            if covered.contains(id) {
                continue;
            }
            let uid = row["message_uid"].as_str().filter(|s| !s.is_empty());
            if let Some(carried) = request.replacements.iter().find(|r| {
                r["_row_id"].as_i64() == Some(*id) || uid.is_some_and(|key| r["message_uid"] == key)
            }) {
                if !matches_held(&held_message(carried), row) {
                    return Err("Stale carried row".into());
                }
            } else {
                after.push(row.clone());
            }
        }
        if let Some(patch) = &options.model_config_patch {
            let prior: Option<String> = tx
                .query_row(
                    "SELECT model_config FROM sessions WHERE id=?1",
                    [sid],
                    |row| row.get(0),
                )
                .map_err(db_error)?;
            let mut cfg: Value =
                serde_json::from_str(prior.as_deref().filter(|s| !s.is_empty()).unwrap_or("{}"))
                    .map_err(|e| e.to_string())?;
            let cfg_map = cfg.as_object_mut().ok_or("Invalid model configuration")?;
            for (key, value) in patch
                .as_object()
                .ok_or("Invalid model configuration patch")?
            {
                if value.is_null() {
                    cfg_map.remove(key);
                } else {
                    cfg_map.insert(key.clone(), value.clone());
                }
            }
            tx.execute(
                "UPDATE sessions SET model_config=?1 WHERE id=?2",
                params![cfg.to_string(), sid],
            )
            .map_err(db_error)?;
        }
        if let Some(prompt) = &options.system_prompt {
            tx.execute(
                "UPDATE sessions SET system_prompt=?1 WHERE id=?2",
                params![prompt, sid],
            )
            .map_err(db_error)?;
        }
        for row in &mut after {
            if let Some(fields) = row.as_object_mut() {
                for key in [
                    "_row_id",
                    "_db_persisted",
                    "_canonical_row",
                    "_db_row_snapshot",
                ] {
                    fields.remove(key);
                }
            }
        }
        let (_, mut stamps) = replace_active(&tx, sid, revision, holder, count, &after)?;
        stamps.truncate(request.replacements.len());
        tx.commit().map_err(db_error)?;
        Ok(Some(stamps))
    }
}

crate::native::inputs::fields! {
    Message {
        row_id ["_row_id"],
    }
    Msg {
        compressed_summary ["_compressed_summary"],
        content,
        display_kind,
        display_metadata,
        effect_disposition,
        finish_reason,
        message_id,
        observed,
        platform_message_id,
        timestamp,
        tool_call_id,
        tool_calls,
        tool_name,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Session {
        model_config,
        parent_session_id,
        source,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    LiveView {
        content,
    }
    TargetRow {
        active,
        content,
        display_metadata,
    }
}

crate::native::inputs::required! {
    ActiveLock {
        holder,
    }
    ChildRow {
        id,
    }
    Cur {
        active,
        id,
    }
    Current {
        parent_session_id,
    }
    Lease {
        expires_at,
        holder,
    }
    LockRow {
        expires_at,
        holder,
    }
    Msg {
        content,
        display_metadata,
        role,
        tool_calls,
    }
    Parent {
        end_reason,
    }
    Row {
        absorbed_message_uids,
        active,
        api_content,
        compacted,
        content,
        display_identity,
        display_kind,
        display_metadata,
        display_order,
        generation,
        id,
        message_uid,
        observed,
        platform_message_id,
        reasoning_content,
        role,
        session_id,
        timestamp,
        tool_call_id,
        tool_call_uid,
        tool_calls,
        tool_name,
    }
    Tr {
        tool_call_uids,
        tool_calls,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Msg {
        platform_message_id_or_message_id ["platform_message_id", "message_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        branched_from ["_branched_from"],
        delegate_from ["_delegate_from"],
        reset_from ["_reset_from"],
    }
    Msg {
        api_content,
    }
    Previous {
        emoji,
    }
    Reaction {
        seen,
    }
}

crate::native::inputs::edits! {
    Msg {
        pop_compressed_summary remove ["_compressed_summary"] => 0,
        pop_content_bytes remove ["_content_bytes"] => null,
        pop_content_chars remove ["_content_chars"] => null,
        pop_content_truncated remove ["_content_truncated"] => 0,
        pop_display_identity remove ["display_identity"] => null,
        pop_display_order remove ["display_order"] => null,
    }
}

crate::native::inputs::assign! {
    Msg {
        set_api_content ["api_content"],
        set_compressed_summary ["_compressed_summary"] => true,
        set_content ["content"],
        set_content_bytes ["content_bytes"],
        set_content_chars ["content_chars"],
        set_content_truncated ["content_truncated"] => true,
        set_display_kind ["display_kind"],
        set_display_metadata ["display_metadata"],
        set_message_id ["message_id"],
        set_observed ["observed"] => true,
        set_platform_message_id ["platform_message_id"],
        set_reasoning_content ["reasoning_content"],
        set_row_id ["_row_id"],
        set_timestamp ["timestamp"],
        set_tool_calls ["tool_calls"],
    }
    Reaction {
        set_seen ["seen"] => true,
    }
    TargetRow {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Msg {
        display_metadata_is_not_null ["display_metadata"] ne => null,
        has_tool_calls ["tool_calls"] truthy,
    }
    Session {
        source_is_tool ["source"] eq => "tool",
    }
    TargetRow {
        has_active ["active"] truthy,
    }
}

/// Scan only tool results in the granted profile. JSON array binding keeps
/// the variable count constant even for large selections. Row order is
/// significant: the most recent valid announcement supersedes older ones.
pub(crate) fn visit_pr_outputs(
    db: &Connection,
    owner: &str,
    ids: &[String],
    mut visit: impl FnMut(&str, &str),
) -> rusqlite::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut stmt = db.prepare(
        "SELECT m.session_id,m.body FROM messages m JOIN sessions s ON s.id=m.session_id
         WHERE m.session_id IN (SELECT value FROM json_each(?1))
           AND (s.profile_name IS NULL OR s.profile_name=?2)
           AND s.hidden=0 AND s.archived IN (0,1)
           AND instr(m.body,'/pull/')>0 ORDER BY m.rowid",
    )?;
    let mut rows = stmt.query(params![serde_json::json!(ids).to_string(), owner])?;
    while let Some(r) = rows.next()? {
        let value = r.get_ref(1)?;
        let Ok(bytes) = value.as_bytes() else {
            continue;
        };
        let Ok(doc) = serde_json::from_slice::<Value>(bytes) else {
            continue;
        };
        if doc["role"] != "tool"
            || doc["display_kind"] == "hidden"
            || doc["display_metadata"]["model_only"] == true
            || doc["display_metadata"]["model_only"] == 1
        {
            continue;
        }
        if let Some(content) = doc["content"].as_str() {
            visit(&r.get::<_, String>(0)?, content);
        }
    }
    Ok(())
}

/// A peer is scoped by its source as well as its route. A missing counter
/// denotes a conversation with no recorded reset boundary.
pub fn latest_conversation_boundary(
    db: &Connection,
    session_key: &str,
    source: &str,
) -> rusqlite::Result<Option<i64>> {
    if session_key.is_empty() || source.is_empty() {
        return Ok(None);
    }
    let generation = super::sql_common::conversation_generation(db, source, session_key)?;
    Ok((generation > 0).then_some(generation))
}

/// Count the same display slots as a stored transcript, never the physical
/// row count. Refuse oversized segments rather than loading them on every poll.
pub fn display_message_count(db: &Connection, sid: &str) -> rusqlite::Result<usize> {
    super::sql_common::in_one_read(db, |db| {
        if !display_read_fits(db, &[sid.to_owned()], 4096, 8 * 1024 * 1024)? {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let rows = super::stored_reads::display_generations(db, &[sid.to_owned()])?;
        Ok(rows
            .into_iter()
            .map(|(_, slot)| slot)
            .collect::<HashSet<_>>()
            .len())
    })
}

/// Check the actual message bodies, even if a session's counters are stale.
pub(crate) fn display_read_fits(
    db: &Connection,
    ids: &[String],
    rows: i64,
    bytes: i64,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT count(*)<=?2 AND coalesce(sum(n),0)<=?3 FROM
        (SELECT length(CAST(body AS BLOB)) AS n FROM messages
         WHERE session_id IN (SELECT value FROM json_each(?1)) LIMIT ?2+1)",
        params![serde_json::json!(ids).to_string(), rows, bytes],
        |r| r.get(0),
    )
}
