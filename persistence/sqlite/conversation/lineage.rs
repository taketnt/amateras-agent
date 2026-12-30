//! Compression segment navigation and atomic publication for the body-JSON schema.
use super::_store::{
    messages_sql,
    sql_common::{self, in_one_read, CONTINUATION_EDGE},
    turn_clock,
    uid_projection::{stored_rows, UidGroups},
    worker_lifecycle,
};
use crate::persistence::{
    conversation::{
        lineage::*,
        messages::{ConversationMessage, NewMessage, RowStamp},
        sessions::{is_automatic_end_reason, SessionRecord},
    },
    core::identity::{MessageId, SessionId},
};
use rusqlite::{params, Connection, Error, OptionalExtension, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
pub fn ensure_lineage_schema(db: &Connection) -> Result<()> {
    for k in [
        "compression_fallback_streak",
        "compression_ineffective_count",
        "compression_overload_streak",
        "compression_recovery_deadline",
    ] {
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name=?)",
            [k],
            |r| r.get::<_, bool>(0),
        )? {
            continue;
        }
        let ty = if k.ends_with("deadline") {
            "REAL"
        } else {
            "INTEGER NOT NULL DEFAULT 0"
        };
        db.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {k} {ty}"))?;
    }
    Ok(())
}
fn clock() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
fn exists(db: &Connection, id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
        [id],
        |r| r.get(0),
    )
}
fn next(db: &Connection, id: &str, tool: bool, oldest: bool) -> Result<Option<String>> {
    let edge = if tool {
        CONTINUATION_EDGE.replace(
            "COALESCE(c.source,'')!='tool'",
            "c.source='tool' AND p.source='tool'",
        )
    } else {
        CONTINUATION_EDGE.into()
    };
    let order = if oldest {
        "c.started_at ASC,c.id ASC".to_string()
    } else {
        format!("CASE WHEN c.end_reason='compression' THEN 0 WHEN c.ended_at IS NULL THEN 1 ELSE 2 END,{} DESC,c.started_at DESC,c.id DESC",sql_common::sql_session_last_active("c"))
    };
    db.query_row(&format!("SELECT c.id FROM sessions p JOIN sessions c ON c.parent_session_id=p.id WHERE p.id=? AND {edge} ORDER BY {order} LIMIT 1"),[id],|r|r.get(0)).optional()
}
fn walk(db: &Connection, id: &str, tool: bool, oldest: bool) -> Result<Vec<SessionId>> {
    let mut out = vec![SessionId(id.into())];
    let mut seen = HashSet::from([id.to_owned()]);
    while out.len() < 100 {
        let Some(child) = next(db, &out[out.len() - 1].0, tool, oldest)? else {
            break;
        };
        if !seen.insert(child.clone()) {
            break;
        }
        out.push(SessionId(child));
    }
    Ok(out)
}
fn top(db: &Connection, id: &str, tool: bool) -> Result<String> {
    if !tool {
        return Ok(sql_common::resume_lineage_ids(db, id)?
            .into_iter()
            .next()
            .unwrap_or_else(|| id.into()));
    }
    let edge = CONTINUATION_EDGE.replace(
        "COALESCE(c.source,'')!='tool'",
        "c.source='tool' AND p.source='tool'",
    );
    let mut q=db.prepare(&format!("SELECT p.id FROM sessions c JOIN sessions p ON p.id=c.parent_session_id WHERE c.id=? AND {edge}"))?;
    let mut root = id.to_owned();
    let mut seen = HashSet::new();
    while seen.len() < 100 && seen.insert(root.clone()) {
        let Some(parent) = q.query_row([&root], |r| r.get::<_, String>(0)).optional()? else {
            break;
        };
        root = parent;
    }
    Ok(root)
}
fn fork(db: &Connection, id: &str) -> Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND parent_session_id IS NOT NULL AND (source='tool' OR json_extract(model_config,'$._branched_from') IS NOT NULL OR json_extract(model_config,'$._delegate_from') IS NOT NULL OR json_extract(model_config,'$._forked_from') IS NOT NULL OR json_extract(model_config,'$._reset_from') IS NOT NULL))",[id],|r|r.get(0))
}
fn stamp(db: &Connection, id: &str) -> Result<i64> {
    let source: Option<String> = db
        .query_row(
            "SELECT created_source FROM sessions WHERE id=?",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(source) = source.filter(|v| !matches!(v.as_str(), "" | "local" | "unknown")) else {
        return Ok(0);
    };
    let ids = sql_common::resume_lineage_ids(db, id)?;
    let mut changed = 0;
    for pair in ids.windows(2).rev() {
        if next(db, &pair[0], false, false)?.as_ref() != Some(&pair[1]) {
            break;
        }
        changed+=db.execute("UPDATE sessions SET created_source=? WHERE id=? AND coalesce(created_source,'') IN ('','local','unknown')",params![source,pair[0]])? as i64;
    }
    Ok(changed)
}
fn wire(m: &NewMessage) -> Result<Value> {
    m.validate().map_err(|_| Error::InvalidQuery)?;
    if m.timestamp.is_some_and(|n| !n.is_finite()) {
        return Err(Error::InvalidQuery);
    }
    let mut v = json!({"role":m.role,"content":m.content,"timestamp":m.timestamp,"tool_name":m.tool_name,"tool_call_id":m.tool_call_id,"finish_reason":m.finish_reason,
        "api_content":m.api_content,"display_kind":m.display_kind,"display_metadata":m.display_metadata,"platform_message_id":m.platform_message_id,"effect_disposition":m.effect_disposition,"reasoning":m.reasoning,"reasoning_content":m.reasoning_content,"reasoning_details":m.reasoning_details,"codex_reasoning_items":m.codex_reasoning_items,"codex_message_items":m.codex_message_items,"message_uid":m.message_uid,"_tool_call_uid":m.tool_call_uid,"_tool_call_uids":m.tool_call_uids,"token_count":m.token_count});
    v.as_object_mut()
        .ok_or(Error::InvalidQuery)?
        .retain(|_, val| !val.is_null());
    v["content"] = m.content.clone();
    if !m.tool_calls.is_empty() {
        v["tool_calls"] = json!(m.tool_calls)
    }
    if !m.absorbed_message_uids.is_empty() {
        v["_absorbed_message_uids"] = json!(m.absorbed_message_uids)
    }
    if !m.data_use.is_empty() {
        v["data_use"] = json!(m.data_use)
    }
    if m.compressed_summary {
        v["_compressed_summary"] = json!(true)
    }
    if m.observed {
        v["observed"] = json!(true)
    }
    Ok(v)
}
pub struct SQLiteLineageRepository<'a> {
    db: &'a Connection,
}
impl<'a> SQLiteLineageRepository<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self { db }
    }
    fn number(&self, id: &str, column: &str) -> Result<i64> {
        Ok(self
            .db
            .query_row(
                &format!("SELECT coalesce({column},0) FROM sessions WHERE id=?"),
                [id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }
    fn set_number(&self, id: &str, column: &str, n: i64) -> Result<()> {
        self.db.execute(
            &format!("UPDATE sessions SET {column}=? WHERE id=?"),
            params![n.max(0), id],
        )?;
        Ok(())
    }
}
// Walk only the newest eligible child, including empty intermediate sessions.
// Older databases lack created_source and must stay readable without migration.
fn resume_descendant(db: &Connection, tip: &SessionId) -> Result<SessionId> {
    use crate::persistence::sqlite::_state::common::RESET_END_REASONS;
    let old = sql_common::absent_optional_columns(db, "sessions", &["created_source"])?
        .contains("created_source");
    let worker_filter = if old {
        ""
    } else {
        "
AND NOT (coalesce(c.created_source,'')='subagent'
 AND json_extract(CASE WHEN json_valid(c.model_config) THEN c.model_config END,'$._chat_adopted') IS NULL
 AND NOT EXISTS (SELECT 1 FROM sessions w WHERE w.id=c.parent_session_id AND w.end_reason='compression'
 AND (w.created_source='subagent' OR w.source='subagent' OR
 coalesce(json_extract(CASE WHEN json_valid(w.model_config) THEN w.model_config END,'$._delegate_from'),'')!='')
 AND json_extract(CASE WHEN json_valid(w.model_config) THEN w.model_config END,'$._chat_adopted') IS NULL))"
    };
    let reasons = serde_json::to_string(RESET_END_REASONS).expect("static reset reasons");
    let mut child=db.prepare(&format!("SELECT c.id FROM sessions c WHERE c.parent_session_id=?1
 AND coalesce(c.source,'')!='tool'
 AND CASE WHEN json_valid(c.model_config) THEN
 json_extract(c.model_config,'$._branched_from') IS NULL AND json_extract(c.model_config,'$._delegate_from') IS NULL
 AND json_extract(c.model_config,'$._reset_from') IS NULL ELSE 1 END
 AND NOT EXISTS (SELECT 1 FROM sessions p WHERE p.id=c.parent_session_id AND p.end_reason IN (SELECT value FROM json_each(?2))
 AND c.session_key!='' AND c.session_key=p.session_key)
 {worker_filter} ORDER BY c.started_at DESC,c.id DESC LIMIT 1"))?;
    let mut has_rows = db.prepare("SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?)")?;
    let mut current = tip.0.clone();
    let mut best = tip.clone();
    let mut seen = HashSet::new();
    for _ in 0..32 {
        if current.is_empty() || !seen.insert(current.clone()) {
            break;
        }
        if has_rows.query_row([&current], |r| r.get::<_, bool>(0))? {
            best = SessionId(current.clone());
        }
        let Some(next) = child
            .query_row(params![current, reasons], |r| r.get::<_, String>(0))
            .optional()?
        else {
            break;
        };
        current = next;
    }
    Ok(best)
}

impl LineageRepository for SQLiteLineageRepository<'_> {
    type Error = Error;
    fn publish_compression_child(
        &self,
        parent: SessionId,
        child: CompressionChild,
        handoff: Vec<NewMessage>,
        o: PublishCompressionChildOptions,
    ) -> Result<Vec<RowStamp>> {
        child.validate().map_err(|_| Error::InvalidQuery)?;
        let id = &child.session_id.0;
        if handoff.is_empty()
            || id == &parent.0
            || !o.lease_ttl_seconds.is_finite()
            || o.lease_ttl_seconds <= 0.0
        {
            return Err(Error::InvalidQuery);
        }
        let tx = rusqlite::Transaction::new_unchecked(
            self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let now = clock();
        let holder = o
            .compression_lock_holder
            .as_deref()
            .filter(|s| !s.is_empty());
        if o.require_lease_refresh && holder.is_some() {
            tx.execute(
                "UPDATE compression_locks SET expires_at=? WHERE session_id=? AND holder=?",
                params![now + o.lease_ttl_seconds, parent.0, holder],
            )?;
        }
        if o.require_compression_lease&&!tx.query_row("SELECT EXISTS(SELECT 1 FROM compression_locks WHERE session_id=? AND holder=? AND expires_at>?)",params![parent.0,holder,now],|r|r.get::<_,bool>(0))?{return Err(Error::InvalidQuery)}
        let (ended, reason, raw): (bool, Option<String>, Option<String>) = tx.query_row(
            "SELECT ended_at IS NOT NULL,end_reason,model_config FROM sessions WHERE id=?",
            [&parent.0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        if ended && !is_automatic_end_reason(reason.as_deref()) || exists(&tx, id)? {
            return Err(Error::InvalidQuery);
        }
        let prior: Value =
            serde_json::from_str(raw.as_deref().unwrap_or("{}")).unwrap_or(Value::Null);
        let mut cfg = child.model_config.unwrap_or_default();
        let continuation = !cfg.contains_key("_branched_from") && !cfg.contains_key("_reset_from");
        if continuation {
            for k in [
                "onboarding_run",
                "prompt_refresh_epoch",
                "_chat_adopted",
                "cron_inbox",
                "cron_inbox_continued",
                "_worktrees",
            ] {
                if let Some(v) = prior.get(k) {
                    cfg.entry(k.to_owned()).or_insert_with(|| v.clone());
                }
            }
        }
        let fields = json!({"parent_session_id":parent.0,"model":child.model,"model_config":cfg,"system_prompt":child.system_prompt,"cwd":child.cwd,"profile_name":child.profile_name});
        worker_lifecycle::insert_session_row_in_transaction(
            &tx,
            id,
            &child.source,
            &fields,
            child.profile_name.as_deref().unwrap_or_default(),
            now,
        )?;
        tx.execute("UPDATE sessions AS c SET (user_id,session_key,chat_id,chat_type,thread_id,display_name,origin_json,git_repo_root,cwd,profile_name,tool_names,created_source,archived,pinned,turn_started_at)=
            (SELECT user_id,session_key,chat_id,chat_type,thread_id,display_name,origin_json,git_repo_root,coalesce(?3,cwd),coalesce(profile_name,?4),tool_names,
            CASE WHEN coalesce(created_source,'') NOT IN ('','unknown','local') THEN created_source WHEN c.source NOT IN ('local','unknown') THEN c.source END,
            CASE WHEN ?5 THEN archived ELSE 0 END,CASE WHEN ?5 THEN pinned ELSE 0 END,CASE WHEN ?5 THEN turn_started_at END FROM sessions WHERE id=?2) WHERE c.id=?1",
            params![id,parent.0,child.cwd,child.profile_name,continuation])?;
        let mut rows = handoff.iter().map(wire).collect::<Result<Vec<_>>>()?;
        let mut tail = Vec::new();
        let excluded: HashSet<_> = o
            .excluded_tail_ids
            .unwrap_or_default()
            .into_iter()
            .map(|v| v.0)
            .collect();
        let skip: HashSet<_> = o
            .excluded_tail_uids
            .unwrap_or_default()
            .into_iter()
            .collect();
        if let Some(mark) = o.watermark {
            let mut q=tx.prepare("SELECT rowid,body FROM messages WHERE session_id=?1 AND rowid>?2 AND (?3 IS NULL OR rowid<=?3) AND coalesce(json_extract(body,'$.active'),1)=1 ORDER BY rowid")?;
            let mut cursor =
                q.query(params![parent.0, mark.0, o.watermark_ceiling.map(|m| m.0)])?;
            while let Some(row) = cursor.next()? {
                if excluded.contains(&row.get::<_, i64>(0)?) {
                    continue;
                }
                let mut v: Value = serde_json::from_str(&row.get::<_, String>(1)?)
                    .map_err(|_| Error::InvalidQuery)?;
                if v["message_uid"].as_str().is_some_and(|u| skip.contains(u)) {
                    continue;
                }
                v.as_object_mut()
                    .ok_or(Error::InvalidQuery)?
                    .remove("_row_id");
                tail.push(v);
            }
        }
        for (m, v) in handoff.iter().zip(&mut rows) {
            if v["timestamp"].is_null() && m.message_uid.is_some() {
                let stamp:Option<f64>=tx.query_row("SELECT min(json_extract(body,'$.timestamp')) FROM messages WHERE session_id=? AND json_extract(body,'$.message_uid')=?",params![parent.0,m.message_uid],|r|r.get(0))?;
                if let Some(t) = stamp {
                    v["timestamp"] = json!(t);
                }
            }
        }
        messages_sql::stamp_compaction_summary_timestamps(
            &mut rows,
            None,
            tail.iter()
                .filter_map(|v| v["timestamp"].as_f64())
                .min_by(f64::total_cmp),
        );
        rows.extend(tail);
        let mut stamps = Vec::new();
        for (seq, row) in rows.iter_mut().enumerate() {
            if row["message_uid"].as_str().is_none_or(str::is_empty) {
                let uid: String =
                    tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
                row["message_uid"] = json!(uid);
            }
            let timestamp = row["timestamp"].as_f64().unwrap_or(now);
            row["timestamp"] = json!(timestamp);
            tx.execute(
                "INSERT INTO messages(session_id,seq,body) VALUES(?,?,?)",
                params![id, seq, row.to_string()],
            )?;
            if let Some(m) = handoff.get(seq) {
                stamps.push(RowStamp {
                    id: MessageId(tx.last_insert_rowid()),
                    timestamp,
                    db_row_snapshot: None,
                    message_uid: row["message_uid"]
                        .as_str()
                        .ok_or(Error::InvalidQuery)?
                        .into(),
                    tool_call_uids: m.tool_call_uids.clone(),
                    tool_call_uid: m.tool_call_uid.clone(),
                });
            }
        }
        tx.execute(
            "UPDATE sessions SET row_count=?,revision=revision+1,updated_at=? WHERE id=?",
            params![rows.len(), now as i64, id],
        )?;
        if tx.execute("UPDATE sessions SET ended_at=?,end_reason='compression',revision=revision+1 WHERE id=?",params![now,parent.0])?!=1{return Err(Error::InvalidQuery)}
        if continuation {
            turn_clock::restore_turn_clock(&tx, id)?;
            stamp(&tx, id)?;
        }
        tx.commit()?;
        Ok(stamps)
    }

    fn reopen_orphaned_compression(&self, sid: SessionId) -> Result<bool> {
        let tx = rusqlite::Transaction::new_unchecked(
            self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if next(&tx, &sid.0, false, false)?.is_some() {
            return Ok(false);
        }
        let now = clock();
        tx.execute(
            "DELETE FROM compression_locks WHERE session_id=? AND expires_at<?",
            params![sid.0, now],
        )?;
        let changed=tx.execute("UPDATE sessions SET ended_at=NULL,end_reason=NULL,revision=revision+1 WHERE id=?1 AND ended_at IS NOT NULL AND end_reason='compression' AND NOT EXISTS(SELECT 1 FROM compression_locks WHERE session_id=?1) AND NOT EXISTS(SELECT 1 FROM sessions WHERE parent_session_id=?1 AND source='tool')",[&sid.0])?;
        if changed != 0 {
            turn_clock::restore_turn_clock(&tx, &sid.0)?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }
    fn finalize_orphaned_compression_children(&self) -> Result<i64> {
        let now = clock();
        Ok(self.db.execute("UPDATE sessions SET ended_at=?,end_reason='orphaned_compression',revision=revision+1 WHERE api_call_count=0 AND end_reason IS NULL AND ended_at IS NULL AND started_at<? AND parent_session_id IS NOT NULL AND EXISTS(SELECT 1 FROM sessions p WHERE p.id=sessions.parent_session_id AND p.end_reason='compression' AND p.ended_at IS NOT NULL) AND EXISTS(SELECT 1 FROM messages m WHERE m.session_id=sessions.id)",params![now,now-604800.0])? as i64)
    }
    fn stamp_legacy_compression_chains(&self) -> Result<i64> {
        let tx = self.db.unchecked_transaction()?;
        let ids = {
            let mut q=tx.prepare("SELECT id FROM sessions WHERE parent_session_id IS NOT NULL AND coalesce(created_source,'') NOT IN ('','local','unknown')")?;
            let rows = q.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>>>()?
        };
        let mut count = 0;
        for id in ids {
            count += stamp(&tx, &id)?;
        }
        tx.commit()?;
        Ok(count)
    }
    fn set_compression_fallback_streak(&self, sid: SessionId, n: i64) -> Result<()> {
        self.set_number(&sid.0, "compression_fallback_streak", n)
    }
    fn set_compression_ineffective_count(&self, sid: SessionId, n: i64) -> Result<()> {
        self.set_number(&sid.0, "compression_ineffective_count", n)
    }
    fn set_compression_overload_streak(&self, sid: SessionId, n: i64) -> Result<()> {
        self.set_number(&sid.0, "compression_overload_streak", n)
    }
    fn increment_compression_overload_streak(&self, sid: SessionId) -> Result<Option<i64>> {
        self.db.query_row("UPDATE sessions SET compression_overload_streak=compression_overload_streak+1 WHERE id=? RETURNING compression_overload_streak",[sid.0],|r|r.get(0)).optional()
    }
    fn set_compression_recovery_deadline(
        &self,
        sid: SessionId,
        deadline: Option<f64>,
    ) -> Result<()> {
        if deadline.is_some_and(|n| !n.is_finite()) {
            return Err(Error::InvalidQuery);
        }
        self.db.execute(
            "UPDATE sessions SET compression_recovery_deadline=? WHERE id=?",
            params![deadline, sid.0],
        )?;
        Ok(())
    }
    fn tip(&self, sid: SessionId) -> Result<SessionId> {
        Ok(self.chain(sid.clone())?.pop().unwrap_or(sid))
    }
    fn lineage(&self, sid: SessionId) -> Result<Vec<SessionId>> {
        in_one_read(self.db, |db| {
            if !exists(db, &sid.0)? {
                return Ok(vec![]);
            }
            if fork(db, &sid.0)? {
                return Ok(vec![sid]);
            }
            walk(db, &top(db, &sid.0, false)?, false, true)
        })
    }
    fn chain(&self, sid: SessionId) -> Result<Vec<SessionId>> {
        in_one_read(self.db, |db| walk(db, &sid.0, false, false))
    }
    fn conversation_root(&self, sid: SessionId) -> Result<SessionId> {
        in_one_read(self.db, |db| top(db, &sid.0, false).map(SessionId))
    }
    fn tool_rotation_root(&self, sid: SessionId) -> Result<SessionId> {
        in_one_read(self.db, |db| top(db, &sid.0, true).map(SessionId))
    }
    fn rotation_lineage(&self, sid: SessionId) -> Result<Vec<SessionId>> {
        in_one_read(self.db, |db| {
            let tool: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND source='tool')",
                [&sid.0],
                |r| r.get(0),
            )?;
            if tool {
                walk(db, &top(db, &sid.0, true)?, true, true)
            } else {
                self.lineage(sid)
            }
        })
    }
    fn is_fork_child(&self, sid: SessionId) -> Result<bool> {
        fork(self.db, &sid.0)
    }
    fn is_compression_child(&self, child: SessionRecord) -> Result<bool> {
        let Some(parent) = child.parent_session_id else {
            return Ok(false);
        };
        if parent.0.is_empty()
            || child.source == "tool"
            || ["_branched_from", "_delegate_from", "_reset_from"]
                .iter()
                .any(|key| {
                    child.model_config.get(*key).and_then(Value::as_str) == Some(parent.0.as_str())
                })
        {
            return Ok(false);
        }
        self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND end_reason='compression')",
            [parent.0],
            |r| r.get(0),
        )
    }
    fn resolve_resume_target(&self, sid: SessionId) -> Result<SessionId> {
        if sid.0.is_empty() {
            return Ok(sid);
        }
        Ok(in_one_read(self.db, |db| {
            let tip = self.tip(sid.clone()).unwrap_or_else(|_| sid.clone());
            Ok(resume_descendant(db, &tip).unwrap_or(tip))
        })
        .unwrap_or(sid))
    }
    fn resume_lineage_ids(&self, sid: SessionId) -> Result<Vec<SessionId>> {
        in_one_read(self.db, |db| {
            Ok(sql_common::resume_lineage_ids(db, &sid.0)?
                .into_iter()
                .map(SessionId)
                .collect())
        })
    }
    fn delegated_child_lineage_ids(&self, sid: SessionId) -> Result<Vec<SessionId>> {
        in_one_read(self.db, |db| {
            let mut chain = vec![sid];
            while chain.len() < 100 {
                let current = &chain[chain.len() - 1].0;
                let parent=db.query_row("SELECT p.id FROM sessions p JOIN sessions c ON p.id=c.parent_session_id WHERE c.id=? AND p.end_reason='compression' AND json_extract(c.model_config,'$._delegate_from') IS NOT NULL AND json_extract(c.model_config,'$._delegate_from')=json_extract(p.model_config,'$._delegate_from')",[current],|r|r.get::<_,String>(0)).optional()?;
                let Some(id) = parent.map(SessionId) else {
                    break;
                };
                if chain.contains(&id) {
                    break;
                }
                chain.push(id);
            }
            chain.reverse();
            Ok(chain)
        })
    }
    fn delegate_descendant_ids(&self, sid: SessionId) -> Result<Vec<SessionId>> {
        in_one_read(self.db, |db| {
            let seeds = sql_common::resume_lineage_ids(db, &sid.0)?;
            let mut q=db.prepare("WITH RECURSIVE seed(id) AS (
                SELECT id FROM sessions WHERE id IN (SELECT value FROM json_each(?)) AND json_extract(model_config,'$._delegate_from') IS NULL),
                descendants(id) AS (
                SELECT c.id FROM sessions c JOIN seed ON seed.id=c.parent_session_id WHERE json_extract(c.model_config,'$._delegate_from') IS NOT NULL
                UNION SELECT c.id FROM descendants d JOIN sessions p ON d.id=p.id JOIN sessions c ON c.parent_session_id=p.id
                WHERE json_extract(c.model_config,'$._delegate_from') IS NOT NULL OR (p.end_reason='compression' AND json_extract(c.model_config,'$._branched_from') IS NULL AND json_extract(c.model_config,'$._reset_from') IS NULL))
                SELECT s.id FROM sessions s JOIN descendants d ON s.id=d.id ORDER BY s.started_at,s.id")?;
            let rows = q.query_map([json!(seeds).to_string()], |r| {
                r.get::<_, String>(0).map(SessionId)
            })?;
            rows.collect()
        })
    }
    fn current_segments(&self, ids: Vec<SessionId>) -> Result<HashMap<SessionId, SessionId>> {
        in_one_read(self.db, |db| {
            let mut out = HashMap::new();
            for id in ids {
                if exists(db, &id.0)? {
                    let current = self.tip(id.clone())?;
                    out.insert(id, current);
                }
            }
            Ok(out)
        })
    }
    fn ancestor_display_prefix(&self, sid: SessionId) -> Result<Vec<ConversationMessage>> {
        in_one_read(self.db, |db| {
            let mut out = Vec::new();
            let mut seen = HashSet::new();
            let ids = sql_common::resume_lineage_ids(db, &sid.0)?;
            for segment in ids.into_iter().rev() {
                let rows = stored_rows(db, &segment)?;
                for row in UidGroups::new(&rows).project(&rows).into_iter().rev() {
                    if row["display_kind"] == "hidden"
                        || row["display_metadata"]["model_only"] == true
                    {
                        continue;
                    }
                    if let Some(uid) = row["message_uid"].as_str().filter(|s| !s.is_empty()) {
                        if !seen.insert(uid.to_string()) {
                            continue;
                        }
                    }
                    if segment != sid.0 {
                        out.push(
                            ConversationMessage::from_openai_message(&row)
                                .map_err(|_| Error::InvalidQuery)?,
                        );
                    }
                }
            }
            out.reverse();
            Ok(out)
        })
    }
    fn compression_fallback_streak(&self, sid: SessionId) -> Result<i64> {
        self.number(&sid.0, "compression_fallback_streak")
    }
    fn compression_ineffective_count(&self, sid: SessionId) -> Result<i64> {
        self.number(&sid.0, "compression_ineffective_count")
    }
    fn compression_overload_streak(&self, sid: SessionId) -> Result<i64> {
        self.number(&sid.0, "compression_overload_streak")
    }
    fn compression_recovery_deadline(&self, sid: SessionId) -> Result<f64> {
        Ok(self
            .db
            .query_row(
                "SELECT coalesce(compression_recovery_deadline,0.0) FROM sessions WHERE id=?",
                [sid.0],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn resume_without_created_source_is_bounded_and_read_only() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE sessions(id PRIMARY KEY,parent_session_id,source,model_config,end_reason,started_at,session_key);
CREATE TABLE messages(session_id);
WITH RECURSIVE path(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM path WHERE n<34)
INSERT INTO sessions SELECT CAST(n AS TEXT),CAST(n-1 AS TEXT),'cli',NULL,NULL,n,NULL FROM path;
INSERT INTO messages SELECT id FROM sessions; PRAGMA query_only=ON;")?;
        let repo = SQLiteLineageRepository::new(&db);
        assert_eq!(
            repo.resolve_resume_target("0".into())?,
            SessionId("31".into())
        );
        assert_eq!(
            repo.resolve_resume_target("missing".into())?,
            SessionId("missing".into())
        );
        Ok(())
    }
    #[test]
    fn resume_follows_latest_continuation_with_rows() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(r#"CREATE TABLE sessions(id PRIMARY KEY,parent_session_id,source,created_source,model_config,end_reason,started_at,ended_at,last_activity_at,last_active,updated_at,session_key);
CREATE TABLE messages(session_id,body);
INSERT INTO sessions(id,parent_session_id,source,created_source,model_config,end_reason,started_at,session_key) VALUES
('root',NULL,'cli',NULL,NULL,'compression',1,'k'),
('tip','root','cli',NULL,NULL,NULL,2,'k'),
('next','tip','cli',NULL,NULL,'idle',3,'k'),
('reset','next','cli',NULL,NULL,NULL,4,'k'),
('tool','tip','tool',NULL,NULL,NULL,5,'k'),
('branch','tip','cli',NULL,'{"_branched_from":"tip"}',NULL,6,'k'),
('delegate','tip','cli','subagent',NULL,NULL,7,'k');
INSERT INTO messages(session_id) VALUES('tip'),('next'),('reset'),('tool'),('branch'),('delegate');"#)?;
        let repo = SQLiteLineageRepository::new(&db);
        assert_eq!(
            repo.resolve_resume_target("root".into())?,
            SessionId("next".into())
        );
        db.execute("DELETE FROM messages WHERE session_id='next'", [])?;
        assert_eq!(
            repo.resolve_resume_target("root".into())?,
            SessionId("tip".into())
        );
        Ok(())
    }
}
