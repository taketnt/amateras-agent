//! SQLite coordination for session compression and conversation-wide turns.
//! Claims are serialized by SQLite across processes. Refresh and release are
//! qualified by holder so an expired owner can never displace its successor.
use crate::agent::compaction::{
    conversation_compression_lease::LockApi, conversation_compression_store::ConversationReader,
};
use crate::persistence::sqlite::{
    _schema_ddl::ensure_compression_schema,
    conversation::_store::compression::{snapshot, write_hygiene_deadline, CooldownSnapshot},
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, MutexGuard, TryLockError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const TURN_LEASE_SWEEP_GRACE_SECONDS: f64 = 86_400.;
pub const DEFAULT_TTL_SECONDS: f64 = 300.;

fn now() -> Result<f64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .map_err(|e| e.to_string())
}

fn error(e: rusqlite::Error) -> String {
    e.to_string()
}

/// Only a confirmed missing local PID may override the TTL. Foreign namespace,
/// unstamped, reused and same-process PIDs are insufficient evidence.
#[cfg(target_os = "linux")]
fn holder_process_is_dead(holder: &str) -> bool {
    use std::fs;
    let field = |prefix: &str| {
        holder.split(':').find_map(|part| {
            part.strip_prefix(prefix)
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        })
    };
    let Some(pid) = field("pid=").and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let Some(ns) = field("pidns=") else {
        return false;
    };
    let Ok(local) = fs::read_link("/proc/self/ns/pid") else {
        return false;
    };
    if local.to_str() != Some(format!("pid:[{ns}]").as_str()) {
        return false;
    }
    // A restricted /proc can hide a live process. In that case rely on expiry.
    let Ok(mounts) = fs::read_to_string("/proc/self/mounts") else {
        return false;
    };
    let visible = mounts.lines().any(|line| {
        let mut parts = line.split_whitespace();
        parts.nth(1) == Some("/proc")
            && parts.next() == Some("proc")
            && parts
                .next()
                .is_some_and(|flags| !flags.split(',').any(|flag| flag.starts_with("hidepid=")))
    });
    visible
        && matches!(fs::metadata(format!("/proc/{pid}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

#[cfg(not(target_os = "linux"))]
fn holder_process_is_dead(_: &str) -> bool {
    false
}

#[derive(Clone, Copy)]
enum LeaseKind {
    Compression,
    Turn,
}

fn claim_lease_row(
    conn: &Connection,
    kind: LeaseKind,
    key: &str,
    holder: &str,
    now: f64,
    expires_at: f64,
) -> rusqlite::Result<bool> {
    let (table, column) = match kind {
        LeaseKind::Compression => ("compression_locks", "session_id"),
        LeaseKind::Turn => ("session_turn_leases", "conversation_id"),
    };
    let select = format!("SELECT holder, expires_at FROM {table} WHERE {column} = ?1");
    let row = conn
        .query_row(&select, [key], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
        })
        .optional()?;
    if let Some((prior, expiry)) = row {
        let expired = match kind {
            LeaseKind::Compression => expiry < now,
            LeaseKind::Turn => expiry <= now,
        };
        if expired || holder_process_is_dead(&prior) {
            conn.execute(
                &format!("DELETE FROM {table} WHERE {column} = ?1 AND holder = ?2"),
                params![key, prior],
            )?;
        }
    }
    conn.execute(&format!(
        "INSERT OR IGNORE INTO {table} ({column}, holder, acquired_at, expires_at) VALUES (?1,?2,?3,?4)"
    ), params![key,holder,now,expires_at])?;
    let owner = conn
        .query_row(&select, [key], |r| r.get::<_, String>(0))
        .optional()?;
    Ok(owner.as_deref() == Some(holder))
}

struct SessionRow {
    parent: Option<String>,
    source: Option<String>,
    model_config: Option<String>,
    end_reason: Option<String>,
}

impl SessionRow {
    fn explicit_fork(&self, parent: &str) -> bool {
        if self.source.as_deref() == Some("tool") {
            return true;
        }
        let Some(config) = self
            .model_config
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
        else {
            return false;
        };
        ["_branched_from", "_delegate_from", "_reset_from"]
            .iter()
            .any(|key| config[*key].as_str() == Some(parent))
    }
}

/// Resolve using the same transaction as the lease operation. An inherited
/// branch marker counts only when it names this row's immediate parent.
fn turn_key(conn: &Connection, session_id: &str) -> rusqlite::Result<String> {
    let mut stmt = conn.prepare(
        "SELECT parent_session_id, source, model_config, end_reason FROM sessions WHERE id = ?1",
    )?;
    let mut read = |id: &str| {
        stmt.query_row([id], |row| {
            Ok(SessionRow {
                parent: row.get(0)?,
                source: row.get(1)?,
                model_config: row.get(2)?,
                end_reason: row.get(3)?,
            })
        })
        .optional()
    };
    let mut key = session_id.to_owned();
    let mut seen = HashSet::from([key.clone()]);
    let mut current = read(&key)?;
    while let Some(row) = current {
        let Some(parent) = row.parent.as_deref().filter(|id| !id.is_empty()) else {
            break;
        };
        if row.explicit_fork(parent) || !seen.insert(parent.to_owned()) {
            break;
        }
        let Some(next) = read(parent)? else { break };
        if next.end_reason.as_deref() != Some("compression") {
            break;
        }
        key = parent.to_owned();
        current = Some(next);
    }
    Ok(key)
}

pub struct SQLiteCoordinationRepository {
    conn: Mutex<Connection>,
    reader: Option<Arc<dyn ConversationReader + Send + Sync>>,
}

fn advance_hygiene(db: &Connection, key: &str) -> rusqlite::Result<u64> {
    if key.is_empty() {
        return Ok(1);
    }
    db.execute(
        "INSERT INTO gateway_hygiene_state(session_key,failure_streak) VALUES(?1,1)
 ON CONFLICT(session_key) DO UPDATE SET failure_streak=gateway_hygiene_state.failure_streak+1",
        [key],
    )?;
    db.query_row(
        "SELECT failure_streak FROM gateway_hygiene_state WHERE session_key=?1",
        [key],
        |row| row.get(0),
    )
}
fn clear_hygiene(db: &Connection, key: &str) -> rusqlite::Result<()> {
    if !key.is_empty() {
        db.execute(
            "DELETE FROM gateway_hygiene_state WHERE session_key=?1",
            [key],
        )?;
    }
    Ok(())
}

impl SQLiteCoordinationRepository {
    pub fn increment_hygiene_failure_streak(&self, key: &str) -> Result<u64, String> {
        if key.is_empty() {
            return Ok(1);
        }
        self.write(None, |db| advance_hygiene(db, key))
    }
    pub fn reset_hygiene_failure_streak(&self, key: &str) -> Result<(), String> {
        if key.is_empty() {
            return Ok(());
        }
        self.write(None, |db| clear_hygiene(db, key))
    }
    pub fn hygiene_cooldown(&self, sid: &str) -> Result<Option<CooldownSnapshot>, String> {
        let db = self.connection(None)?;
        snapshot(&db, sid).map_err(error)
    }
    /// The counter follows the conversation across rotations. The deadline belongs
    /// to this transcript. A failed or missing transcript must roll back both.
    pub fn record_hygiene_failure(
        &self,
        key: &str,
        sid: &str,
        deadline: impl FnOnce(u64) -> f64,
        reason: &str,
    ) -> Result<u64, String> {
        self.write(None, |db| {
            let streak = advance_hygiene(db, key)?;
            write_hygiene_deadline(db, sid, Some(deadline(streak)), Some(reason))?;
            Ok(streak)
        })
    }
    pub fn defer_hygiene(&self, sid: &str, until: f64, reason: &str) -> Result<(), String> {
        self.write(None, |db| {
            write_hygiene_deadline(db, sid, Some(until), Some(reason))
        })
    }
    pub fn clear_hygiene_failure(&self, key: &str, sid: &str) -> Result<(), String> {
        self.write(None, |db| {
            write_hygiene_deadline(db, sid, None, None)?;
            clear_hygiene(db, key)
        })
    }
    pub fn new(mut conn: Connection) -> rusqlite::Result<Self> {
        ensure_compression_schema(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            reader: None,
        })
    }

    /// Supply only the transcript reader of the same durable session store.
    /// Without it the lock makes no claim about concurrent append safety.
    pub fn with_conversation_reader(
        mut self,
        reader: Arc<dyn ConversationReader + Send + Sync>,
    ) -> Self {
        self.reader = Some(reader);
        self
    }

    fn connection(&self, patience: Option<Duration>) -> Result<MutexGuard<'_, Connection>, String> {
        let Some(limit) = patience else {
            return self
                .conn
                .lock()
                .map_err(|_| "coordination mutex poisoned".into());
        };
        let started = Instant::now();
        loop {
            match self.conn.try_lock() {
                Ok(conn) => return Ok(conn),
                Err(TryLockError::Poisoned(_)) => return Err("coordination mutex poisoned".into()),
                Err(TryLockError::WouldBlock) => {
                    let left = limit.saturating_sub(started.elapsed());
                    if left.is_zero() {
                        return Err("coordination write patience exhausted".into());
                    }
                    std::thread::sleep(left.min(Duration::from_millis(2)));
                }
            }
        }
    }

    fn write<T>(
        &self,
        patience: Option<Duration>,
        operation: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        let start = Instant::now();
        let mut conn = self.connection(patience)?;
        let original = if let Some(limit) = patience {
            let ms = conn
                .query_row("PRAGMA busy_timeout", [], |r| r.get::<_, u64>(0))
                .map_err(error)?;
            let wait = limit
                .saturating_sub(start.elapsed())
                .min(Duration::from_millis(i32::MAX as u64));
            conn.busy_timeout(wait).map_err(error)?;
            Some(Duration::from_millis(ms))
        } else {
            None
        };
        let result = (|| -> rusqlite::Result<T> {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let value = operation(&tx)?;
            tx.commit()?;
            Ok(value)
        })();
        if let Some(timeout) = original {
            conn.busy_timeout(timeout).map_err(error)?;
        }
        result.map_err(error)
    }

    pub fn try_acquire_compression_lock(
        &self,
        sid: &str,
        holder: &str,
        ttl: f64,
    ) -> Result<bool, String> {
        if sid.is_empty() || holder.is_empty() || !ttl.is_finite() {
            return Ok(false);
        }
        let at = now()?;
        Ok(self
            .write(None, |conn| {
                claim_lease_row(conn, LeaseKind::Compression, sid, holder, at, at + ttl)
            })
            .unwrap_or_else(|_| {
                eprintln!("Could not acquire compression lock for {sid}");
                false
            }))
    }

    /// Expiry alone does not revoke a still-unclaimed row. A succeeding owner
    /// changes the holder and thereby prevents an old heartbeat from reviving it.
    pub fn refresh_compression_lock(
        &self,
        sid: &str,
        holder: &str,
        ttl: f64,
    ) -> Result<bool, String> {
        if sid.is_empty() || holder.is_empty() || !ttl.is_finite() {
            return Ok(false);
        }
        let expires = now()? + ttl;
        Ok(self
            .write(None, |conn| {
                conn.execute(
                    "UPDATE compression_locks SET expires_at=?1 WHERE session_id=?2 AND holder=?3",
                    params![expires, sid, holder],
                )
                .map(|n| n > 0)
            })
            .unwrap_or_else(|_| {
                eprintln!("Could not refresh compression lock for {sid}");
                false
            }))
    }

    pub fn release_compression_lock(&self, sid: &str, holder: &str) -> Result<(), String> {
        if sid.is_empty() {
            return Ok(());
        }
        self.write(None, |conn| {
            conn.execute(
                "DELETE FROM compression_locks WHERE session_id=?1 AND holder=?2",
                [sid, holder],
            )?;
            Ok(())
        })
    }

    pub fn get_compression_lock_holder(&self, sid: &str) -> Result<Option<String>, String> {
        if sid.is_empty() {
            return Ok(None);
        }
        self.connection(None)?
            .query_row(
                "SELECT holder FROM compression_locks WHERE session_id=?1 AND expires_at>=?2",
                params![sid, now()?],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)
    }

    pub fn try_acquire_turn_lease(
        &self,
        sid: &str,
        holder: &str,
        ttl: f64,
    ) -> Result<bool, String> {
        self.try_acquire_turn_lease_with_patience(sid, holder, ttl, None)
    }

    pub fn try_acquire_turn_lease_with_patience(
        &self,
        sid: &str,
        holder: &str,
        ttl: f64,
        patience: Option<Duration>,
    ) -> Result<bool, String> {
        if sid.is_empty() || holder.is_empty() || !ttl.is_finite() {
            return Ok(false);
        }
        let at = now()?;
        self.write(patience, |conn| {
            conn.execute(
                "DELETE FROM session_turn_leases WHERE expires_at < ?1",
                [at - TURN_LEASE_SWEEP_GRACE_SECONDS],
            )?;
            let key = turn_key(conn, sid)?;
            claim_lease_row(conn, LeaseKind::Turn, &key, holder, at, at + ttl.max(0.1))
        })
    }

    pub fn refresh_turn_lease(&self, sid: &str, holder: &str, ttl: f64) -> Result<bool, String> {
        self.refresh_turn_lease_with_patience(sid, holder, ttl, None)
    }

    pub fn refresh_turn_lease_with_patience(
        &self,
        sid: &str,
        holder: &str,
        ttl: f64,
        patience: Option<Duration>,
    ) -> Result<bool, String> {
        if sid.is_empty() || holder.is_empty() || !ttl.is_finite() {
            return Ok(false);
        }
        let expires = now()? + ttl.max(0.1);
        self.write(patience, |conn| {
            let key = turn_key(conn,sid)?;
            conn.execute("UPDATE session_turn_leases SET expires_at=?1 WHERE conversation_id=?2 AND holder=?3",
                params![expires,key,holder]).map(|n|n>0)
        })
    }

    pub fn release_turn_lease(&self, sid: &str, holder: &str) -> Result<(), String> {
        if sid.is_empty() || holder.is_empty() {
            return Ok(());
        }
        self.write(None, |conn| {
            let key = turn_key(conn, sid)?;
            conn.execute(
                "DELETE FROM session_turn_leases WHERE conversation_id=?1 AND holder=?2",
                params![key, holder],
            )?;
            Ok(())
        })
    }

    pub fn turn_lease_expires_at(&self, sid: &str, holder: &str) -> Result<Option<f64>, String> {
        if sid.is_empty() || holder.is_empty() {
            return Ok(None);
        }
        let mut conn = self.connection(None)?;
        let tx = conn.transaction().map_err(error)?;
        let key = turn_key(&tx, sid).map_err(error)?;
        let expiry = tx
            .query_row(
                "SELECT expires_at FROM session_turn_leases WHERE conversation_id=?1 AND holder=?2",
                params![key, holder],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)?;
        tx.commit().map_err(error)?;
        Ok(expiry)
    }

    pub fn list_active_turn_lease_ids(&self) -> Vec<String> {
        let read =
            || -> Result<Vec<(String, String)>, String> {
                let cutoff = now()?;
                let conn = self.connection(None)?;
                let mut stmt = conn.prepare(
                "SELECT conversation_id,holder FROM session_turn_leases WHERE expires_at>?1"
            ).map_err(error)?;
                let rows = stmt
                    .query_map([cutoff], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(error)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(error)
            };
        read()
            .unwrap_or_else(|_| {
                eprintln!("Could not enumerate active turn leases");
                Vec::new()
            })
            .into_iter()
            .filter_map(|(id, holder)| {
                (!id.is_empty() && !holder_process_is_dead(&holder)).then_some(id)
            })
            .collect()
    }

    pub fn list_unexpired_turn_lease_holders(
        &self,
        at: f64,
    ) -> Result<Option<Vec<String>>, String> {
        let conn = self.connection(None)?;
        let exists:bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='session_turn_leases')",
            [], |r|r.get(0)).map_err(error)?;
        if !exists {
            return Ok(None);
        }
        let mut stmt = conn
            .prepare("SELECT holder FROM session_turn_leases WHERE expires_at>?1")
            .map_err(error)?;
        let rows = stmt
            .query_map([at], |r| r.get::<_, String>(0))
            .map_err(error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map(Some)
            .map_err(error)
    }
}

impl LockApi for SQLiteCoordinationRepository {
    fn conversation_reader(&self) -> Option<&dyn ConversationReader> {
        self.reader
            .as_deref()
            .map(|reader| reader as &dyn ConversationReader)
    }
    fn try_acquire_compression_lock(
        &self,
        sid: &str,
        holder: &str,
        ttl: f64,
    ) -> Result<bool, String> {
        Self::try_acquire_compression_lock(self, sid, holder, ttl)
    }
    fn refresh_compression_lock(&self, sid: &str, holder: &str, ttl: f64) -> Result<bool, String> {
        Self::refresh_compression_lock(self, sid, holder, ttl)
    }
    fn release_compression_lock(&self, sid: &str, holder: &str) -> Result<(), String> {
        Self::release_compression_lock(self, sid, holder)
    }
}
