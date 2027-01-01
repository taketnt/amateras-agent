//! Session-scoped compression state in the same SQLite file as the transcript.
use crate::agent::compaction::conversation_compression_store as rollback;
use crate::agent::context_compressor::{Cooldown, CooldownStore};
use crate::persistence::sqlite::_schema_ddl::ensure_compression_schema;
use rusqlite::{params, Connection, OptionalExtension, Result, TransactionBehavior};

#[derive(Clone, Debug, PartialEq)]
pub struct CooldownSnapshot {
    pub until: Option<f64>,
    pub error: Option<String>,
}

/// Caller owns the write transaction, including any corresponding session-key streak.
pub(crate) fn write_hygiene_deadline(
    db: &Connection,
    sid: &str,
    until: Option<f64>,
    reason: Option<&str>,
) -> Result<()> {
    if sid.is_empty() || until.is_some_and(|t| !t.is_finite()) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let changed = if let Some(deadline) = until {
        db.execute("UPDATE sessions SET compression_failure_cooldown_until=CASE WHEN compression_failure_cooldown_until>?1 THEN compression_failure_cooldown_until ELSE ?1 END,compression_failure_error=?2 WHERE id=?3",params![deadline,reason,sid])?
    } else {
        db.execute("UPDATE sessions SET compression_failure_cooldown_until=NULL,compression_failure_error=NULL WHERE id=?1",[sid])?
    };
    if changed != 1 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}
pub(crate) fn snapshot(db: &Connection, sid: &str) -> Result<Option<CooldownSnapshot>> {
    if sid.is_empty() {
        return Ok(None);
    }
    db.query_row("SELECT compression_failure_cooldown_until,compression_failure_error FROM sessions WHERE id=?1",[sid],
 |r|Ok(CooldownSnapshot{until:r.get(0)?,error:r.get(1)?})).optional()
}

pub struct CompressionStore<'a> {
    pub(super) db: &'a Connection,
}
impl<'a> CompressionStore<'a> {
    pub fn new(db: &'a mut Connection) -> Result<Self> {
        ensure_compression_schema(db)?;
        Ok(Self { db })
    }
    pub fn get_compression_failure_cooldown_row(
        &self,
        sid: &str,
    ) -> Result<Option<CooldownSnapshot>> {
        snapshot(self.db, sid)
    }
    /// A deleted session has no cooldown to restore. A newly created row must
    /// never inherit the failed attempt's state.
    pub fn restore_compression_failure_cooldown_row(
        &self,
        sid: &str,
        before: Option<&CooldownSnapshot>,
    ) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        if let Some(row) = before {
            tx.execute("UPDATE sessions SET compression_failure_cooldown_until=?1,compression_failure_error=?2 WHERE id=?3",params![row.until,row.error,sid])?;
        }
        if let Some(actual) = snapshot(&tx, sid)? {
            if Some(&actual) != before {
                return Err(rusqlite::Error::InvalidParameterName(
                    "compression cooldown restore mismatch".into(),
                ));
            }
        }
        tx.commit()
    }
    pub fn get_compression_recovery_deadline(&self, sid: &str) -> Result<f64> {
        Ok(self
            .db
            .query_row(
                "SELECT compression_recovery_deadline FROM sessions WHERE id=?1",
                [sid],
                |r| r.get::<_, Option<f64>>(0),
            )
            .optional()?
            .flatten()
            .unwrap_or_default())
    }
    pub fn set_compression_recovery_deadline(
        &self,
        sid: &str,
        deadline: Option<f64>,
    ) -> Result<()> {
        if !sid.is_empty() {
            self.db.execute(
                "UPDATE sessions SET compression_recovery_deadline=?1 WHERE id=?2",
                params![deadline.filter(|t| *t > 0.), sid],
            )?;
        }
        Ok(())
    }
    pub fn increment_compression_overload_streak(&self, sid: &str) -> Result<Option<i64>> {
        if sid.is_empty() {
            return Ok(None);
        }
        self.db.query_row("UPDATE sessions SET compression_overload_streak=compression_overload_streak+1 WHERE id=?1 RETURNING compression_overload_streak",[sid],|r|r.get(0)).optional()
    }
}
macro_rules! counter {
    ($get:ident,$set:ident,$column:literal) => {
        impl CompressionStore<'_> {
            pub fn $get(&self, sid: &str) -> Result<i64> {
                if sid.is_empty() {
                    return Ok(0);
                }
                Ok(self
                    .db
                    .query_row(
                        concat!("SELECT ", $column, " FROM sessions WHERE id=?1"),
                        [sid],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or_default())
            }
            pub fn $set(&self, sid: &str, n: i64) -> Result<()> {
                if !sid.is_empty() {
                    self.db.execute(
                        concat!("UPDATE sessions SET ", $column, "=?1 WHERE id=?2"),
                        params![n.max(0), sid],
                    )?;
                }
                Ok(())
            }
        }
    };
}
counter!(
    get_compression_fallback_streak,
    set_compression_fallback_streak,
    "compression_fallback_streak"
);
counter!(
    get_compression_ineffective_count,
    set_compression_ineffective_count,
    "compression_ineffective_count"
);
counter!(
    get_compression_overload_streak,
    set_compression_overload_streak,
    "compression_overload_streak"
);

impl CooldownStore for CompressionStore<'_> {
    type Error = rusqlite::Error;
    fn read(&mut self, sid: &str, now: f64) -> Result<Option<Cooldown>> {
        Ok(snapshot(self.db, sid)?.and_then(|r| {
            r.until.filter(|t| *t > now).map(|until| Cooldown {
                until,
                error: r.error,
            })
        }))
    }
    fn record(&mut self, sid: &str, row: Cooldown) -> Result<()> {
        if !sid.is_empty() {
            self.db.execute("UPDATE sessions SET compression_failure_cooldown_until=CASE WHEN compression_failure_cooldown_until>?1 THEN compression_failure_cooldown_until ELSE ?1 END,compression_failure_error=?2 WHERE id=?3",params![row.until,row.error,sid])?;
        }
        Ok(())
    }
    fn clear(&mut self, sid: &str) -> Result<()> {
        if !sid.is_empty() {
            self.db.execute("UPDATE sessions SET compression_failure_cooldown_until=NULL,compression_failure_error=NULL WHERE id=?1",[sid])?;
        }
        Ok(())
    }
}

impl rollback::CooldownStore for CompressionStore<'_> {
    fn read_snapshot(&self, sid: &str) -> std::result::Result<rollback::CooldownSnapshot, String> {
        let row = snapshot(self.db, sid).map_err(|e| e.to_string())?;
        Ok(rollback::CooldownSnapshot {
            session_exists: row.is_some(),
            cooldown_until: row.as_ref().and_then(|r| r.until),
            error: row.and_then(|r| r.error),
        })
    }
    fn restore(
        &self,
        sid: &str,
        previous: &rollback::CooldownSnapshot,
    ) -> std::result::Result<(), String> {
        let row = previous.session_exists.then(|| CooldownSnapshot {
            until: previous.cooldown_until,
            error: previous.error.clone(),
        });
        self.restore_compression_failure_cooldown_row(sid, row.as_ref())
            .map_err(|e| e.to_string())
    }
    fn record(
        &self,
        sid: &str,
        until: f64,
        error: Option<&str>,
    ) -> std::result::Result<(), String> {
        CooldownStore::record(
            &mut CompressionStore { db: self.db },
            sid,
            Cooldown {
                until,
                error: error.map(str::to_owned),
            },
        )
        .map_err(|e| e.to_string())
    }
    fn clear(&self, sid: &str) -> std::result::Result<(), String> {
        CooldownStore::clear(&mut CompressionStore { db: self.db }, sid).map_err(|e| e.to_string())
    }
}

use crate::agent::compaction::conversation_compression_recovery::RecoveryStore;
use serde_json::{json, Value};
use std::collections::HashSet;

pub(super) fn db_error(e: rusqlite::Error) -> String {
    e.to_string()
}
pub(super) fn clock() -> std::result::Result<f64, String> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .map_err(|e| e.to_string())
}

// Only an explicit compression boundary can link two turns. A reset,
// delegated task, tool run or user-created branch is a separate history.
const CHILD: &str = "SELECT c.id FROM sessions p JOIN sessions c ON c.parent_session_id=p.id
 WHERE p.id=?1 AND p.end_reason='compression' AND COALESCE(c.source,'')!='tool'
 AND json_extract(COALESCE(NULLIF(c.model_config,''),'{}'),'$._branched_from') IS NULL
 AND json_extract(COALESCE(NULLIF(c.model_config,''),'{}'),'$._delegate_from') IS NULL
 AND json_extract(COALESCE(NULLIF(c.model_config,''),'{}'),'$._reset_from') IS NULL
 AND (COALESCE(c.created_source,'')!='subagent' OR
 ((p.source='subagent' OR p.created_source='subagent' OR COALESCE(json_extract(COALESCE(NULLIF(p.model_config,''),'{}'),'$._delegate_from'),'')!='')
 AND json_extract(COALESCE(NULLIF(p.model_config,''),'{}'),'$._chat_adopted') IS NULL))
 ORDER BY CASE WHEN c.end_reason='compression' THEN 0 WHEN c.ended_at IS NULL THEN 1 ELSE 2 END,
 COALESCE(c.last_activity_at,c.updated_at,c.started_at) DESC,c.started_at DESC,c.id DESC LIMIT 1";

impl CompressionStore<'_> {
    pub fn get_compression_chain(&self, root: &str) -> Result<Vec<String>> {
        if root.is_empty() {
            return Ok(vec![]);
        }
        let tx = self.db.unchecked_transaction()?;
        let mut ids = vec![root.to_owned()];
        let mut seen = HashSet::from([root.to_owned()]);
        {
            let mut query = tx.prepare(CHILD)?;
            for _ in 0..1000 {
                let next: Option<String> = query
                    .query_row([ids.last().unwrap()], |r| r.get(0))
                    .optional()?;
                let Some(id) = next else {
                    break;
                };
                if id.is_empty() || !seen.insert(id.clone()) {
                    break;
                }
                ids.push(id);
            }
        }
        tx.commit()?;
        Ok(ids)
    }
}

impl rollback::ConversationReader for CompressionStore<'_> {
    fn active_watermark(&self, sid: &str) -> std::result::Result<Option<i64>, String> {
        self.db
            .query_row(
                "SELECT MAX(rowid) FROM messages WHERE session_id=?1",
                [sid],
                |r| r.get(0),
            )
            .map_err(db_error)
    }
    fn read_conversation(
        &self,
        sid: &str,
        include_row_ids: bool,
    ) -> std::result::Result<Vec<Value>, String> {
        let tx = self.db.unchecked_transaction().map_err(db_error)?;
        let expected: usize = tx
            .query_row("SELECT row_count FROM sessions WHERE id=?1", [sid], |r| {
                r.get(0)
            })
            .map_err(db_error)?;
        let mut rows = super::super::messages::read_resume(&tx, sid, expected, expected)?;
        if include_row_ids {
            let mut q = tx
                .prepare("SELECT rowid FROM messages WHERE session_id=?1 ORDER BY seq")
                .map_err(db_error)?;
            let ids = q
                .query_map([sid], |r| r.get::<_, i64>(0))
                .map_err(db_error)?;
            for (row, id) in rows.iter_mut().zip(ids) {
                row["_row_id"] = json!(id.map_err(db_error)?);
                row["_db_persisted"] = Value::Bool(true);
            }
        }
        tx.commit().map_err(db_error)?;
        Ok(rows)
    }
}

impl RecoveryStore for CompressionStore<'_> {
    fn list_row(&self, sid: &str) -> std::result::Result<Option<Value>, String> {
        self.db.query_row("SELECT ended_at,end_reason FROM sessions WHERE id=?1",[sid],|r|{
            Ok(json!({"id":sid,"ended_at":r.get::<_,Option<f64>>(0)?,"end_reason":r.get::<_,Option<String>>(1)?}))
        }).optional().map_err(db_error)
    }
    fn get_session(&self, sid: &str) -> std::result::Result<Option<Value>, String> {
        self.db.query_row("SELECT ended_at,end_reason,system_prompt,parent_session_id FROM sessions WHERE id=?1",[sid],|r|{
            Ok(json!({"id":sid,"ended_at":r.get::<_,Option<f64>>(0)?,"end_reason":r.get::<_,Option<String>>(1)?,
                "system_prompt":r.get::<_,Option<String>>(2)?,"parent_session_id":r.get::<_,Option<String>>(3)?}))
        }).optional().map_err(db_error)
    }
    fn tip(&self, sid: &str) -> std::result::Result<Option<String>, String> {
        Ok(self.get_compression_chain(sid).map_err(db_error)?.pop())
    }
    fn compression_lock_holder(&self, sid: &str) -> std::result::Result<Option<String>, String> {
        self.db
            .query_row(
                "SELECT holder FROM compression_locks WHERE session_id=?1 AND expires_at>=?2",
                params![sid, clock()?],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)
    }
    fn reopen_orphaned_compression(&self, sid: &str) -> std::result::Result<bool, String> {
        if sid.is_empty() {
            return Ok(false);
        }
        let tx = rusqlite::Transaction::new_unchecked(self.db, TransactionBehavior::Immediate)
            .map_err(db_error)?;
        if tx
            .query_row(CHILD, [sid], |_| Ok(()))
            .optional()
            .map_err(db_error)?
            .is_some()
        {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM compression_locks WHERE session_id=?1 AND expires_at<?2",
            params![sid, clock()?],
        )
        .map_err(db_error)?;
        let changed=tx.execute("UPDATE sessions SET ended_at=NULL,end_reason=NULL WHERE id=?1 AND ended_at IS NOT NULL AND end_reason='compression'
        AND NOT EXISTS(SELECT 1 FROM compression_locks WHERE session_id=?1)",[sid]).map_err(db_error)?;
        if changed != 1 {
            return Ok(false);
        }
        tx.commit().map_err(db_error)?;
        Ok(true)
    }
}

pub use super::messages::commit_in_place;

pub(super) fn require_lease(
    conn: &Connection,
    sid: &str,
    holder: &str,
) -> std::result::Result<(), String> {
    let valid:bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM compression_locks WHERE session_id=?1 AND holder=?2 AND expires_at>?3)",
        params![sid,holder,clock()?],|r|r.get(0)).map_err(db_error)?;
    if !valid || sid.is_empty() || holder.is_empty() {
        return Err("Compression lease lost before publication".into());
    }
    Ok(())
}

#[derive(Debug, Default, Clone)]
pub struct PublishOptions {
    pub expected_revision: Option<i64>,
    pub source: Option<String>,
    pub system_prompt: Option<String>,
    pub model_config: Option<Value>,
    pub refresh_ttl_seconds: Option<f64>,
    pub watermark: Option<i64>,
    pub watermark_ceiling: Option<i64>,
    pub excluded_tail_ids: HashSet<i64>,
    pub excluded_tail_uids: HashSet<String>,
}

fn automatic_end(reason: Option<&str>) -> bool {
    matches!(
        reason,
        Some(
            "agent_close"
                | "ws_orphan_reap"
                | "superseded_by_resume"
                | "startup_orphan_reap"
                | "tui_shutdown"
                | "ws_disconnect"
                | "idle_timeout"
                | "lru_evict"
        )
    )
}

fn carried_config(
    raw: Option<&str>,
    options: &PublishOptions,
) -> std::result::Result<Option<String>, String> {
    let mut output = serde_json::Map::new();
    if let Some(raw) = raw.filter(|s| !s.is_empty()) {
        let previous: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        for field in [
            "onboarding_run",
            "prompt_refresh_epoch",
            "_chat_adopted",
            "cron_inbox",
            "cron_inbox_continued",
            "_worktrees",
        ] {
            if let Some(value) = previous.get(field) {
                output.insert(field.to_owned(), value.clone());
            }
        }
    }
    if let Some(config) = &options.model_config {
        let fields = config
            .as_object()
            .ok_or("Invalid child model configuration")?;
        if ["_branched_from", "_reset_from", "_delegate_from"]
            .iter()
            .any(|key| !config[*key].is_null())
        {
            return Err("A fork cannot replace a compression continuation".into());
        }
        output.extend(fields.clone());
    }
    Ok((!output.is_empty()).then(|| Value::Object(output).to_string()))
}

fn surface(value: &str) -> bool {
    !matches!(value, "" | "unknown" | "local")
}

fn stamp_compression_ancestors(
    conn: &Connection,
    child: &str,
    created: &str,
) -> std::result::Result<(), String> {
    let mut current = child.to_owned();
    let mut seen = HashSet::new();
    for _ in 0..1000 {
        let parent: Option<String> = conn
            .query_row(
                "SELECT parent_session_id FROM sessions WHERE id=?1",
                [&current],
                |r| r.get(0),
            )
            .map_err(db_error)?;
        let Some(parent) = parent else { break };
        if !seen.insert(parent.clone()) {
            break;
        }
        let chosen: Option<String> = conn
            .query_row(CHILD, [&parent], |r| r.get(0))
            .optional()
            .map_err(db_error)?;
        if chosen.as_deref() != Some(current.as_str()) {
            break;
        }
        let existing: Option<String> = conn
            .query_row(
                "SELECT created_source FROM sessions WHERE id=?1",
                [&parent],
                |r| r.get(0),
            )
            .map_err(db_error)?;
        if let Some(label) = existing.as_deref().filter(|s| surface(s)) {
            if label != created {
                break;
            }
        } else {
            conn.execute(
                "UPDATE sessions SET created_source=?1 WHERE id=?2",
                params![created, parent],
            )
            .map_err(db_error)?;
        }
        current = parent;
    }
    Ok(())
}

impl CompressionStore<'_> {
    /// Publish a nonempty continuation and end the parent atomically. Appends
    /// above the captured watermark remain on the parent and are copied to
    /// the child after the handoff unless explicitly excluded by row or UID.
    pub fn publish_compression_child(
        &self,
        parent: &str,
        child: &str,
        holder: &str,
        messages: &[Value],
        options: &PublishOptions,
    ) -> std::result::Result<usize, String> {
        if parent.is_empty() || child.trim().is_empty() || child == parent || holder.is_empty() {
            return Err("Invalid compression publication identity".into());
        }
        super::messages::validate(messages)?;
        let tx = rusqlite::Transaction::new_unchecked(self.db, TransactionBehavior::Immediate)
            .map_err(db_error)?;
        if let Some(ttl) = options.refresh_ttl_seconds {
            if !ttl.is_finite() || ttl <= 0. {
                return Err("Invalid lease refresh interval".into());
            }
            let count = tx
                .execute(
                    "UPDATE compression_locks SET expires_at=?1 WHERE session_id=?2 AND holder=?3",
                    params![clock()? + ttl, parent, holder],
                )
                .map_err(db_error)?;
            if count != 1 {
                return Err("Compression lease lost during refresh".into());
            }
        }
        require_lease(&tx, parent, holder)?;
        let (revision, count, ended, reason, raw, source, created) = tx
            .query_row(
                "SELECT revision,row_count,ended_at,end_reason,model_config,source,created_source
             FROM sessions WHERE id=?1",
                [parent],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, usize>(1)?,
                        r.get::<_, Option<f64>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, Option<String>>(6)?,
                    ))
                },
            )
            .optional()
            .map_err(db_error)?
            .ok_or("Compression parent not found")?;
        if revision == i64::MAX
            || options
                .expected_revision
                .is_some_and(|expected| revision != expected)
        {
            return Err("Compression parent changed concurrently".into());
        }
        if ended.is_some() && !automatic_end(reason.as_deref()) {
            return Err("Compression parent already ended".into());
        }
        let source = options
            .source
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&source);
        if source == "tool" {
            return Err("A tool session cannot be a compression continuation".into());
        }
        let creator = created
            .as_deref()
            .filter(|s| surface(s))
            .or_else(|| surface(source).then_some(source));
        let config = carried_config(raw.as_deref(), options)?;
        let original = super::messages::active_rows(&tx, parent, count)?;
        let mut handoff = messages.to_vec();
        let mut consumed = HashSet::new();
        for row in &mut handoff {
            let uid = row["message_uid"].as_str().filter(|s| !s.is_empty());
            if let Some((id, donor)) = original.iter().find(|(id, m)| {
                if consumed.contains(id) {
                    return false;
                }
                if let Some(uid) = uid {
                    return m["message_uid"] == uid;
                }
                ["role", "content", "tool_call_id", "tool_calls", "tool_name"]
                    .iter()
                    .all(|field| m[*field] == row[*field])
            }) {
                consumed.insert(*id);
                if row["timestamp"].is_null() && donor["timestamp"].is_number() {
                    row["timestamp"] = donor["timestamp"].clone();
                }
            }
            if let Some(map) = row.as_object_mut() {
                for key in [
                    "_row_id",
                    "_db_row_snapshot",
                    "_db_persisted",
                    "_canonical_row",
                ] {
                    map.remove(key);
                }
            }
        }
        if let Some(mark) = options.watermark {
            for (id, row) in original {
                if id <= mark
                    || options.watermark_ceiling.is_some_and(|max| id > max)
                    || options.excluded_tail_ids.contains(&id)
                    || row["message_uid"].as_str().is_some_and(|uid| {
                        !uid.is_empty() && options.excluded_tail_uids.contains(uid)
                    })
                {
                    continue;
                }
                handoff.push(row);
            }
        }
        let now = clock()?;
        let inserted = tx.execute(
            "INSERT INTO sessions(id,revision,phase,row_count,todos,updated_at,archived,pinned,
              source,created_source,model_config,parent_session_id,system_prompt,started_at,last_activity_at)
             SELECT ?1,0,phase,?2,todos,CAST(?3 AS INTEGER),CASE WHEN archived=2 THEN 0 ELSE archived END,
              pinned,?4,?5,?6,id,?7,?3,?3 FROM sessions WHERE id=?8 AND revision=?9",
            params![child,handoff.len(),now,source,creator,config,options.system_prompt,parent,revision])
            .map_err(db_error)?;
        if inserted != 1 {
            return Err("Compression child not inserted".into());
        }
        super::super::messages::append_batch(&tx, child, 0, &handoff)?;
        let closed = tx
            .execute(
                "UPDATE sessions SET revision=revision+1,ended_at=?1,end_reason='compression',
              archived=CASE WHEN archived=2 THEN 0 ELSE archived END,updated_at=CAST(?1 AS INTEGER)
             WHERE id=?2 AND revision=?3 AND ended_at IS ?4 AND end_reason IS ?5",
                params![clock()?, parent, revision, ended, reason],
            )
            .map_err(db_error)?;
        if closed != 1 {
            return Err("Compression parent changed during publication".into());
        }
        {
            let mut q = tx
                .prepare(&CHILD.replace("LIMIT 1", "LIMIT 2"))
                .map_err(db_error)?;
            let mut children = q.query([parent]).map_err(db_error)?;
            let preferred = children
                .next()
                .map_err(db_error)?
                .map(|r| r.get::<_, String>(0))
                .transpose()
                .map_err(db_error)?;
            if preferred.as_deref() != Some(child) || children.next().map_err(db_error)?.is_some() {
                return Err("Conflicting compression continuation".into());
            }
        }
        if let Some(label) = creator {
            stamp_compression_ancestors(&tx, child, label)?;
        }
        require_lease(&tx, parent, holder)?;
        tx.commit().map_err(db_error)?;
        Ok(handoff.len())
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        parent_session_id,
        source,
    }
    Session {
        source,
    }
    Snapshot {
        cooldown_until,
        error,
        session_exists => false,
    }
}

pub const CHAIN_CAP: usize = 1000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        end_reason,
        id,
    }
}

crate::native::inputs::required! {
    Current {
        id,
    }
    LockRow {
        expires_at,
        holder,
    }
    NextChild {
        id,
    }
    Parent {
        archived,
        auto_archived,
        chat_id,
        chat_type,
        created_source,
        cwd,
        display_name,
        end_reason,
        ended_at,
        git_branch,
        git_repo_root,
        id,
        model_config,
        origin_json,
        parent_session_id,
        pinned,
        profile_name,
        project_id,
        session_key,
        thread_id,
        tool_names,
        turn_started_at,
        user_id,
    }
    Root {
        id,
        parent_session_id,
    }
    Row {
        created_source,
        end_reason,
        ended_at,
        id,
        parent,
        parent_session_id,
    }
    Step {
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Actual {
        session_exists => false,
    }
    Child {
        parent_session_id,
    }
    Current {
        parent_session_id,
    }
    Parent {
        end_reason,
        source,
    }
}

crate::native::inputs::checks! {
    Current {
        end_reason_is_compression ["end_reason"] eq => "compression",
        end_reason_is_not_compression ["end_reason"] ne => "compression",
    }
    Parent {
        end_reason_is_compression ["end_reason"] eq => "compression",
        end_reason_is_not_compression ["end_reason"] ne => "compression",
        source_is_not_tool ["source"] ne => "tool",
    }
    Row {
        source_is_tool ["source"] eq => "tool",
    }
    Session {
        source_is_not_tool ["source"] ne => "tool",
    }
}
