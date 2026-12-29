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

fn snapshot(db: &Connection, sid: &str) -> Result<Option<CooldownSnapshot>> {
    if sid.is_empty() {
        return Ok(None);
    }
    db.query_row("SELECT compression_failure_cooldown_until,compression_failure_error FROM sessions WHERE id=?1",[sid],
 |r|Ok(CooldownSnapshot{until:r.get(0)?,error:r.get(1)?})).optional()
}

pub struct CompressionStore<'a> {
    db: &'a Connection,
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

fn db_error(e: rusqlite::Error) -> String {
    e.to_string()
}
fn clock() -> std::result::Result<f64, String> {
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
