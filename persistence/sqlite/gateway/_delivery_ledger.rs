//! SQLite delivery obligations. A claim reserves work, it never sends messages.
use super::routing::err;
use crate::{
    cron::jobs_time::now_epoch,
    persistence::{authority::coordination::*, core::errors::PersistenceError},
};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use std::{collections::HashSet, sync::Mutex};

type LedgerResult<T> = Result<T, PersistenceError>;
pub const LEDGER_PATIENCE_S: f64 = 10.0;
pub fn ensure_obligations_table(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS delivery_obligations (
        obligation_id TEXT PRIMARY KEY,session_key TEXT NOT NULL,platform TEXT NOT NULL,chat_id TEXT NOT NULL,
        thread_id TEXT,content TEXT NOT NULL,state TEXT NOT NULL,attempts INTEGER NOT NULL DEFAULT 0,
        created_at REAL NOT NULL,updated_at REAL NOT NULL,owner_pid INTEGER,owner_started_at INTEGER,
        last_error TEXT,adapter_profile TEXT,routing_metadata TEXT);")?;
    for col in ["adapter_profile", "routing_metadata"] {
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('delivery_obligations') WHERE name=?)",
            [col],
            |r| r.get::<_, bool>(0),
        )? {
            db.execute_batch(&format!(
                "ALTER TABLE delivery_obligations ADD COLUMN {col} TEXT"
            ))?;
        }
    }
    Ok(())
}
fn profile(p: Option<&str>) -> &str {
    p.map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
}
fn short(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.chars().take(500).collect())
}

struct Pending {
    work: ClaimedObligation,
    owner: RecordedOwner,
    state: String,
    created: f64,
    updated: f64,
    adapter: Option<String>,
}
fn pending(db: &Connection) -> rusqlite::Result<Vec<Pending>> {
    let mut q=db.prepare("SELECT obligation_id,session_key,platform,chat_id,thread_id,content,state,attempts,created_at,
        owner_pid,owner_started_at,adapter_profile,last_error,updated_at,routing_metadata FROM delivery_obligations
        WHERE state IN ('pending','attempting','failed') ORDER BY created_at,obligation_id")?;
    let rows = q.query_map([], |r| {
        let adapter: Option<String> = r.get(11)?;
        let work = ClaimedObligation {
            obligation_id: r.get(0)?,
            session_key: r.get(1)?,
            platform: r.get(2)?,
            chat_id: r.get(3)?,
            thread_id: r.get(4)?,
            content: r.get(5)?,
            attempts: r.get(7)?,
            profile: profile(adapter.as_deref()).into(),
            last_error: r.get(12)?,
            routing_metadata: r.get(14)?,
            needs_marker: false,
            marker: None,
            runtime_recovery: false,
            adopted: false,
            not_before: None,
        };
        Ok(Pending {
            work,
            adapter,
            state: r.get(6)?,
            created: r.get(8)?,
            updated: r.get(13)?,
            owner: RecordedOwner {
                pid: r.get(9)?,
                started_at: r.get(10)?,
            },
        })
    })?;
    rows.collect()
}
impl Pending {
    fn owned_failure(&self, owner: &OwnerStamp) -> bool {
        owner.started_at.is_some()
            && self.owner.pid == Some(owner.pid)
            && self.owner.started_at == owner.started_at
            && self.state == "failed"
    }
    fn abandon(&self, tx: &Transaction<'_>, now: f64) -> rusqlite::Result<bool> {
        if self.work.attempts < OBLIGATION_MAX_ATTEMPTS
            && now - self.created <= OBLIGATION_STALE_AFTER_SECONDS as f64
        {
            return Ok(false);
        }
        tx.execute(
            "UPDATE delivery_obligations SET state='abandoned',updated_at=? WHERE obligation_id=?",
            params![now, self.work.obligation_id],
        )?;
        Ok(true)
    }
    fn claim(
        self,
        tx: &Transaction<'_>,
        now: f64,
        owner: &OwnerStamp,
        runtime: bool,
    ) -> rusqlite::Result<Option<ClaimedObligation>> {
        let mut work = self.work;
        let error = work.last_error.as_deref().unwrap_or("");
        let flood = self.state == "failed" && is_flood_error(error);
        let after = if flood {
            flood_not_before(self.updated, error)
        } else {
            0.
        };
        if flood && now < after {
            if runtime {
                return Ok(None);
            }
            let n=tx.execute("UPDATE delivery_obligations SET owner_pid=?,owner_started_at=?,adapter_profile=COALESCE(adapter_profile,'default')
                WHERE obligation_id=? AND owner_pid IS ? AND owner_started_at IS ?",
                params![owner.pid,owner.started_at,work.obligation_id,self.owner.pid,self.owner.started_at])?;
            work.adopted = true;
            work.not_before = Some(after);
            return Ok((n == 1).then_some(work));
        }
        let n=tx.execute("UPDATE delivery_obligations SET owner_pid=?,owner_started_at=?,attempts=attempts+1,updated_at=?,
            adapter_profile=COALESCE(adapter_profile,'default'),state='attempting',last_error=CASE WHEN ? THEN NULL ELSE last_error END
            WHERE obligation_id=? AND owner_pid IS ? AND owner_started_at IS ? AND state=? AND attempts=? AND updated_at=?",
            params![owner.pid,owner.started_at,now,runtime || flood,work.obligation_id,self.owner.pid,self.owner.started_at,self.state,work.attempts,self.updated])?;
        work.needs_marker = self.state != "pending" || work.attempts > 0;
        work.runtime_recovery = runtime;
        work.marker = if flood {
            Some(OBLIGATION_FLOOD_MARKER.into())
        } else if runtime {
            Some(OBLIGATION_RECONNECTED_MARKER.into())
        } else {
            None
        };
        work.attempts += 1;
        Ok((n == 1).then_some(work))
    }
}

pub struct DeliveryObligationVerbs(Mutex<Connection>);
impl DeliveryObligationVerbs {
    pub fn new(db: Connection) -> LedgerResult<Self> {
        ensure_obligations_table(&db).map_err(err)?;
        Ok(Self(Mutex::new(db)))
    }
    fn lock(&self) -> LedgerResult<std::sync::MutexGuard<'_, Connection>> {
        self.0
            .lock()
            .map_err(|_| PersistenceError::StoreUnavailable("delivery ledger unavailable".into()))
    }
    fn write<T>(&self, f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>) -> LedgerResult<T> {
        let mut db = self.lock()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let result = f(&tx).map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(result)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn record_delivery_obligation(
        &self,
        id: &str,
        key: &str,
        platform: &str,
        chat: &str,
        thread: Option<&str>,
        content: &str,
        adapter: Option<&str>,
        owner: &OwnerStamp,
        metadata: Option<&str>,
    ) -> LedgerResult<()> {
        self.write(|tx|{
            let now=now_epoch();
            tx.execute("INSERT OR REPLACE INTO delivery_obligations(obligation_id,session_key,platform,chat_id,thread_id,content,state,
                attempts,created_at,updated_at,owner_pid,owner_started_at,adapter_profile,routing_metadata)
                VALUES(?,?,?,?,?,?,'pending',0,?,?,?,?,?,?)",params![id,key,platform,chat,thread.filter(|s|!s.is_empty()),content,
                    now,now,owner.pid,owner.started_at,profile(adapter),metadata])?;
            tx.execute("DELETE FROM delivery_obligations WHERE state IN ('delivered','abandoned') AND updated_at<?",
                [now-OBLIGATION_RETENTION_SECONDS as f64])?;
            // Never discard a pending obligation merely to meet the retention target.
            tx.execute("DELETE FROM delivery_obligations WHERE obligation_id IN (SELECT obligation_id FROM delivery_obligations
                WHERE state IN ('delivered','abandoned') ORDER BY CASE state WHEN 'delivered' THEN 0 ELSE 1 END,updated_at
                LIMIT (SELECT MAX(COUNT(*)-?,0) FROM delivery_obligations))",[OBLIGATION_MAX_ROWS])?;
            Ok(())
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub fn record_crash_left_reply(
        &self,
        id: &str,
        key: &str,
        platform: &str,
        chat: &str,
        thread: Option<&str>,
        content: &str,
        since: f64,
        adapter: Option<&str>,
    ) -> LedgerResult<()> {
        let now = now_epoch();
        self.lock()?.execute("INSERT OR IGNORE INTO delivery_obligations(obligation_id,session_key,platform,chat_id,thread_id,content,
            state,attempts,created_at,updated_at,adapter_profile) SELECT ?1,?2,?3,?4,?5,?6,'attempting',0,?7,?7,?8
            WHERE NOT EXISTS(SELECT 1 FROM delivery_obligations WHERE session_key=?2 AND content=?6 AND created_at>=?9)",
            params![id,key,platform,chat,thread.filter(|s|!s.is_empty()),content,now,profile(adapter),since]).map_err(err)?;
        Ok(())
    }
    fn set(&self, id: &str, state: &str, error: &str) -> LedgerResult<()> {
        self.lock()?.execute("UPDATE delivery_obligations SET state=?,updated_at=?,last_error=? WHERE obligation_id=?",
            params![state,now_epoch(),short(error),id]).map_err(err)?;
        Ok(())
    }
    pub fn mark_obligation_attempting(&self, id: &str) -> LedgerResult<()> {
        self.set(id, "attempting", "")
    }
    pub fn mark_obligation_delivered(&self, id: &str) -> LedgerResult<()> {
        self.set(id, "delivered", "")
    }
    pub fn mark_obligation_failed(&self, id: &str, error: &str) -> LedgerResult<()> {
        self.set(id, "failed", error)
    }
    pub fn mark_obligation_abandoned(&self, id: &str, error: &str) -> LedgerResult<()> {
        self.set(id, "abandoned", error)
    }
    pub fn release_runtime_obligation_claim(
        &self,
        id: &str,
        error: &str,
        owner: &OwnerStamp,
    ) -> LedgerResult<bool> {
        if owner.started_at.is_none() {
            return Ok(false);
        }
        Ok(self.lock()?.execute("UPDATE delivery_obligations SET state='failed',attempts=MAX(0,attempts-1),updated_at=?,last_error=?
            WHERE obligation_id=? AND state='attempting' AND owner_pid IS ? AND owner_started_at IS ?",
            params![now_epoch(),short(error),id,owner.pid,owner.started_at]).map_err(err)?==1)
    }
    pub fn sweep_recoverable_obligations(
        &self,
        now: Option<f64>,
        platforms: Option<&HashSet<String>>,
        targets: Option<&HashSet<(String, String)>>,
        owner: &OwnerStamp,
        dead: &HashSet<RecordedOwner>,
    ) -> LedgerResult<Vec<ClaimedObligation>> {
        let now = now.unwrap_or_else(now_epoch);
        self.write(|tx| {
            let mut out = Vec::new();
            for p in pending(tx)? {
                if !dead.contains(&p.owner) || p.abandon(tx, now)? {
                    continue;
                }
                if platforms.is_some_and(|v| !v.contains(&p.work.platform))
                    || targets.is_some_and(|v| {
                        !v.contains(&(p.work.platform.clone(), p.work.profile.clone()))
                    })
                {
                    continue;
                }
                if let Some(work) = p.claim(tx, now, owner, false)? {
                    out.push(work);
                }
            }
            Ok(out)
        })
    }
    pub fn sweep_failed_obligations_for_runtime(
        &self,
        platform: &str,
        now: Option<f64>,
        adapter: Option<&str>,
        owner: &OwnerStamp,
        due: &[RetryDue],
    ) -> LedgerResult<Vec<ClaimedObligation>> {
        if owner.started_at.is_none() {
            return Ok(vec![]);
        }
        let now = now.unwrap_or_else(now_epoch);
        self.write(|tx| {
            let mut out = Vec::new();
            let mut rows: std::collections::HashMap<_, _> = pending(tx)?
                .into_iter()
                .map(|p| (p.work.obligation_id.clone(), p))
                .collect();
            for item in due {
                let Some(p) = rows.remove(&item.obligation_id) else {
                    continue;
                };
                if !p.owned_failure(owner)
                    || p.work.platform != platform
                    || p.adapter.as_deref() != Some(profile(adapter))
                    || p.updated != item.updated_at
                    || p.work.last_error != item.last_error
                    || p.work.attempts != item.attempts
                    || p.abandon(tx, now)?
                    || !item.not_before.is_finite()
                    || now < item.not_before
                {
                    continue;
                }
                if let Some(work) = p.claim(tx, now, owner, true)? {
                    out.push(work);
                }
            }
            Ok(out)
        })
    }
    pub fn list_owned_failed_obligations(
        &self,
        owner: &OwnerStamp,
    ) -> LedgerResult<Vec<FailedObligationRow>> {
        Ok(pending(&*self.lock()?)
            .map_err(err)?
            .into_iter()
            .filter(|p| p.owned_failure(owner))
            .map(|p| FailedObligationRow {
                platform: p.work.platform,
                adapter_profile: p.adapter,
                updated_at: p.updated,
                last_error: p.work.last_error,
                attempts: p.work.attempts,
                created_at: p.created,
            })
            .collect())
    }
    pub fn list_runtime_retry_candidates(
        &self,
        platform: &str,
        adapter: Option<&str>,
        owner: &OwnerStamp,
    ) -> LedgerResult<Vec<RetryCandidate>> {
        Ok(pending(&*self.lock()?)
            .map_err(err)?
            .into_iter()
            .filter(|p| {
                p.owned_failure(owner)
                    && p.work.platform == platform
                    && p.adapter.as_deref() == Some(profile(adapter))
            })
            .map(|p| RetryCandidate {
                obligation_id: p.work.obligation_id,
                updated_at: p.updated,
                last_error: p.work.last_error,
                attempts: p.work.attempts,
            })
            .collect())
    }
    pub fn list_obligation_owners(&self) -> LedgerResult<HashSet<RecordedOwner>> {
        Ok(pending(&*self.lock()?)
            .map_err(err)?
            .into_iter()
            .map(|p| p.owner)
            .collect())
    }
    pub fn list_pending_obligation_sessions(&self) -> LedgerResult<HashSet<String>> {
        Ok(pending(&*self.lock()?)
            .map_err(err)?
            .into_iter()
            .map(|p| p.work.session_key)
            .collect())
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Columns {
        adapter_profile ["adapter_profile"],
        routing_metadata ["routing_metadata"],
    }
}
