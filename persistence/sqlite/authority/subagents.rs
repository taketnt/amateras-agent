//! Durable subagent ledger. All transitions are caller-requested. No execution is started here.
use super::bindings::{refusal, sql, text};
use crate::{
    cron::jobs_time::now_epoch,
    persistence::{
        authority::{admissions::Object, subagents::*},
        core::{
            errors::PersistenceError,
            identity::{DelegationId, SessionId},
        },
        sqlite::conversation::_store::model_config::compression_tip_on,
    },
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::sync::Mutex;
use SubagentState::*;

type R<T> = Result<T, PersistenceError>;
const OWED:&str="json_extract(record_json,'$.auto_promised') AND json_extract(record_json,'$.auto_gave_up') IS NULL";
const COLS:&str="subagent_id,state,pinned,stop_cause,owner_pid,owner_started_at,record_json,created_at,updated_at,expires_at";
pub fn ensure_subagent_indexes(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS async_delegations (
    delegation_id TEXT PRIMARY KEY,
    origin_session TEXT NOT NULL,
    origin_ui_session_id TEXT NOT NULL DEFAULT '',
    parent_session_id TEXT,
    state TEXT NOT NULL,
    dispatched_at REAL NOT NULL,
    completed_at REAL,
    updated_at REAL NOT NULL,
    event_json TEXT,
    result_json TEXT,
    delivery_state TEXT NOT NULL DEFAULT 'pending',
    delivery_attempts INTEGER NOT NULL DEFAULT 0,
    delivered_at REAL,
    owner_pid INTEGER,
    owner_started_at INTEGER,
    task_json TEXT,
    owner_execution_id TEXT,
    delivery_claim TEXT,
    delivery_claimed_at REAL,
    origin_session_id TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS resumable_subagents (
    subagent_id TEXT PRIMARY KEY,
    state TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    stop_cause TEXT,
    owner_pid INTEGER,
    owner_started_at INTEGER,
    record_json TEXT NOT NULL,
    created_at REAL NOT NULL,
    updated_at REAL NOT NULL,
    expires_at REAL
);
    CREATE INDEX IF NOT EXISTS idx_resumable_subagents_due ON resumable_subagents(expires_at);
    CREATE INDEX IF NOT EXISTS idx_resumable_subagents_expired ON resumable_subagents(updated_at) WHERE state='expired';
    CREATE INDEX IF NOT EXISTS idx_resumable_subagents_pinned ON resumable_subagents(updated_at) WHERE pinned=1;")
}
fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<SubagentRecord> {
    Ok(SubagentRecord {
        subagent_id: r.get(0)?,
        state: r
            .get::<_, String>(1)?
            .parse()
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        pinned: r.get(2)?,
        stop_cause: r.get(3)?,
        owner_pid: r.get(4)?,
        owner_started_at: r.get(5)?,
        document: serde_json::from_str(&r.get::<_, String>(6)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        expires_at: r.get(9)?,
    })
}
fn get(db: &Connection, id: &str) -> R<Option<SubagentRecord>> {
    db.query_row(
        &format!("SELECT {COLS} FROM resumable_subagents WHERE subagent_id=?"),
        [id],
        read,
    )
    .optional()
    .map_err(sql)
}
fn at(now: Option<f64>) -> f64 {
    now.unwrap_or_else(now_epoch)
}
fn apply(db: &Connection, l: &SubagentLimits, t: f64) -> R<()> {
    db.execute("UPDATE resumable_subagents SET pinned=0,state='expired' WHERE expires_at<=? AND state IN ('resumable','completed','stopped','superseded')",[t]).map_err(sql)?;
    db.execute("UPDATE resumable_subagents SET pinned=0 WHERE pinned=1 AND subagent_id NOT IN
        (SELECT subagent_id FROM resumable_subagents WHERE pinned=1 ORDER BY updated_at DESC LIMIT ?)",[l.max_resumable.max(0)]).map_err(sql)?;
    Ok(())
}
fn save(
    db: &Connection,
    id: &str,
    w: &SubagentWrite,
    t: f64,
    prev: Option<&SubagentRecord>,
) -> R<()> {
    let mut doc = json!(w.document);
    if let Some(obj) = doc.as_object_mut() {
        for k in ["state", "stop_cause", "auto_claim", "auto_cancel"] {
            obj.remove(k);
        }
    }
    let (mut state, mut pinned) = (w.state, w.pinned);
    if let Some(cancel) = prev
        .and_then(|r| r.document.get("auto_cancel"))
        .filter(|v| v.is_object())
    {
        if state == Running {
            doc["auto_cancel"] = cancel.clone();
        }
        if state == Resumable {
            state = text(cancel, "state")?.parse().map_err(refusal)?;
            pinned &= state != Stopped;
            doc["auto_promised"] = json!(false);
            doc["auto_note"] = cancel["note"].clone();
            if let Some(obj) = doc.as_object_mut() {
                obj.remove("auto_gave_up");
            }
        }
    }
    db.execute(&format!("INSERT INTO resumable_subagents({COLS}) VALUES(?,?,?,?,?,?,?,?,?,?)
        ON CONFLICT(subagent_id) DO UPDATE SET state=excluded.state,pinned=excluded.pinned,stop_cause=excluded.stop_cause,
        owner_pid=excluded.owner_pid,owner_started_at=excluded.owner_started_at,record_json=excluded.record_json,
        updated_at=excluded.updated_at,expires_at=excluded.expires_at"),
        params![id,state.as_str(),pinned,w.stop_cause,w.owner_pid,w.owner_started_at,doc.to_string(),t,t,w.expires_at]).map_err(sql)?;
    Ok(())
}
pub fn recover_subagents(
    tx: &Transaction<'_>,
    recoveries: &[SubagentRecovery],
    limits: Option<&SubagentLimits>,
    now: f64,
) -> R<()> {
    for r in recoveries {
        let Some(prev) = get(tx, &r.subagent_id)? else {
            continue;
        };
        if matches!(prev.state, Running | Claimed)
            && prev.owner_pid == r.owner_pid
            && prev.owner_started_at == r.owner_started_at
        {
            save(tx, &r.subagent_id, &r.write, now, Some(&prev))?;
            if let Some(l) = limits {
                apply(tx, l, now)?;
            }
        }
    }
    Ok(())
}
fn superseded(db: &Connection, id: &str) -> R<Option<String>> {
    let tip = compression_tip_on(db, id).map_err(sql)?;
    let reason: Option<Option<String>> = db
        .query_row("SELECT end_reason FROM sessions WHERE id=?", [tip], |r| {
            r.get(0)
        })
        .optional()
        .map_err(sql)?;
    Ok(parent_superseded_note(
        reason.as_ref().and_then(|v| v.as_deref()),
        reason.is_some(),
    ))
}
fn mark(
    db: &Connection,
    id: &str,
    target: Option<SubagentState>,
    note: &str,
    unpin: bool,
    t: f64,
) -> R<bool> {
    Ok(db.execute("UPDATE resumable_subagents SET state=COALESCE(?1,state),updated_at=?2,
        pinned=CASE WHEN ?3 THEN 0 ELSE pinned END,record_json=json_remove(json_set(CASE WHEN ?1 IN ('superseded','stopped')
        THEN json_set(record_json,'$.auto_promised',json('false')) ELSE record_json END,'$.auto_note',?4),'$.auto_claim')
        WHERE subagent_id=?5",params![target.map(SubagentState::as_str),t,unpin,note,id]).map_err(sql)?==1)
}
fn manual(db: &Connection, id: &str, state: StopState, note: &str, t: f64) -> R<bool> {
    Ok(db.execute("UPDATE resumable_subagents SET record_json=json_set(record_json,'$.auto_cancel',json_object('state',?,'note',?)),updated_at=?
        WHERE subagent_id=? AND state='claimed' AND json_extract(record_json,'$.auto_claim') IS NULL",
        params![state.as_str(),note,t,id]).map_err(sql)?==1)
}
fn expired(db: &Connection, id: &str, note: &str, t: f64) -> R<bool> {
    Ok(db.execute(&format!("UPDATE resumable_subagents SET record_json=json_set(record_json,'$.auto_note',?,'$.auto_promised',json('false')),
        updated_at=? WHERE subagent_id=? AND state='expired' AND {OWED}"),params![note,t,id]).map_err(sql)?==1)
}
fn claim(r: &SubagentRecord) -> Option<&str> {
    if r.state != Claimed {
        return None;
    }
    r.document
        .get("auto_claim")?
        .as_str()
        .filter(|s| !s.is_empty())
}
fn attempts_of(r: &SubagentRecord) -> i64 {
    r.document
        .get("auto_attempts")
        .and_then(Value::as_i64)
        .unwrap_or(0)
}
fn confirm(db: &Connection, id: &str, t: f64) -> R<Option<String>> {
    let current = get(db, id)?;
    let Some(parent) = current.as_ref().and_then(claim) else {
        return Ok(Some(AUTO_RESUME_CANCELLED.into()));
    };
    if let Some(reason) = superseded(db, parent)? {
        mark(db, id, Some(Superseded), &reason, false, t)?;
        return Ok(Some(format!("{AUTO_RESUME_CANCELLED}: {reason}")));
    }
    Ok(None)
}
pub struct SQLiteSubagentLedger(Mutex<Connection>);
impl SQLiteSubagentLedger {
    pub fn new(db: Connection) -> R<Self> {
        ensure_subagent_indexes(&db).map_err(sql)?;
        Ok(Self(Mutex::new(db)))
    }
    fn lock(&self) -> R<std::sync::MutexGuard<'_, Connection>> {
        self.0.lock().map_err(|_| refusal("storage_unavailable"))
    }
    fn write<T>(&self, f: impl FnOnce(&Transaction<'_>) -> R<T>) -> R<T> {
        let mut db = self.lock()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let value = f(&tx)?;
        tx.commit().map_err(sql)?;
        Ok(value)
    }
    fn list(&self, filter: &str, args: impl rusqlite::Params) -> R<Vec<SubagentRecord>> {
        let db = self.lock()?;
        let mut q = db
            .prepare(&format!(
                "SELECT {COLS} FROM resumable_subagents WHERE {filter}"
            ))
            .map_err(sql)?;
        let rows = q.query_map(args, read).map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }
}
impl SubagentLedger for SQLiteSubagentLedger {
    fn get_subagent(&self, subagent_id: &str) -> Result<Option<SubagentRecord>, PersistenceError> {
        get(&*self.lock()?, subagent_id)
    }
    fn list_inflight_subagents(&self) -> Result<Vec<SubagentRecord>, PersistenceError> {
        self.list("state IN ('running','claimed')", [])
    }
    fn list_continuable_subagents(&self, unit_id: &str) -> Result<Vec<String>, PersistenceError> {
        Ok(self.list("state='resumable' AND COALESCE(json_extract(record_json,'$.unit_id'),json_extract(record_json,'$.delegation_id'))=? ORDER BY created_at",[unit_id])?.into_iter().map(|r|r.subagent_id).collect())
    }
    fn list_pinned_subagents(
        &self,
        max_resumable: i64,
        now: Option<f64>,
    ) -> Result<Vec<SubagentRecord>, PersistenceError> {
        self.list("pinned=1 AND state IN ('resumable','superseded','running','claimed') AND (expires_at IS NULL OR expires_at>?) ORDER BY updated_at DESC LIMIT ?",params![at(now),max_resumable.max(0)])
    }
    fn list_auto_resume_candidates(
        &self,
        owed_only: bool,
    ) -> Result<Vec<SubagentRecord>, PersistenceError> {
        self.list(&format!("(state='resumable' OR (state='expired' AND {OWED})) AND (?=0 OR ({OWED})) ORDER BY updated_at"),[owed_only])
    }
    fn has_owed_subagents(&self) -> Result<bool, PersistenceError> {
        self.lock()?.query_row(&format!("SELECT EXISTS(SELECT 1 FROM resumable_subagents WHERE state IN ('resumable','expired') AND {OWED})"),[],|r|r.get(0)).map_err(sql)
    }
    fn list_waiting_subagents(
        &self,
        now: Option<f64>,
    ) -> Result<Vec<SubagentRecord>, PersistenceError> {
        self.list(
            &format!("state='resumable' AND {OWED} AND (expires_at IS NULL OR expires_at>?)"),
            [at(now)],
        )
    }
    fn subagent_parent_superseded(
        &self,
        parent_session_id: &SessionId,
    ) -> Result<Option<String>, PersistenceError> {
        superseded(&*self.lock()?, &parent_session_id.0)
    }
    fn get_delegation_route(
        &self,
        delegation_id: &DelegationId,
    ) -> Result<Option<DelegationRoute>, PersistenceError> {
        self.lock()?.query_row("SELECT origin_session,origin_ui_session_id,parent_session_id,origin_session_id,task_json,result_json,dispatched_at,updated_at FROM async_delegations WHERE delegation_id=?",[&delegation_id.0],|r|{
    let parsed=|k:usize|r.get::<_,Option<String>>(k).map(|s|s.and_then(|s|serde_json::from_str::<Value>(&s).ok()));
    Ok(DelegationRoute{delegation_id:delegation_id.clone(),origin_session:r.get(0)?,origin_ui_session_id:r.get(1)?,
        parent_session_id:r.get::<_,Option<String>>(2)?.map(SessionId),origin_session_id:r.get(3)?,task:parsed(4)?,result:parsed(5)?,dispatched_at:r.get(6)?,updated_at:r.get(7)?})
}).optional().map_err(sql)
    }
    fn put_subagent(
        &self,
        subagent_id: &str,
        write: &SubagentWrite,
        expected: Option<&SubagentRecord>,
        limits: Option<&SubagentLimits>,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError> {
        self.write(|tx| {
            let old = get(tx, subagent_id)?;
            if old.as_ref() != expected {
                return Ok(false);
            }
            let t = at(now);
            save(tx, subagent_id, write, t, expected)?;
            if let Some(l) = limits {
                apply(tx, l, t)?;
            }
            Ok(true)
        })
    }
    fn start_auto_resumed_run(
        &self,
        subagent_id: &str,
        write: &SubagentWrite,
        expected: &SubagentRecord,
        owner_pid: i64,
        now: Option<f64>,
    ) -> Result<AutoStart, PersistenceError> {
        self.write(|tx| {
            let t = at(now);
            let old = get(tx, subagent_id)?;
            if old.as_ref() != Some(expected) || expected.owner_pid != Some(owner_pid) {
                return Ok(AutoStart {
                    written: false,
                    cancelled: None,
                });
            }
            let cancelled = confirm(tx, subagent_id, t)?;
            if cancelled.is_none() {
                save(tx, subagent_id, write, t, Some(expected))?;
            }
            Ok(AutoStart {
                written: cancelled.is_none(),
                cancelled,
            })
        })
    }
    fn checkpoint_subagent(
        &self,
        subagent_id: &str,
        cwd: &str,
        repo_baselines: &Object,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError> {
        Ok(self.lock()?.execute("UPDATE resumable_subagents SET record_json=json_set(record_json,'$.cwd',?,'$.repo_baselines',json(?)),updated_at=? WHERE subagent_id=? AND state='running'",params![cwd,json!(repo_baselines).to_string(),at(now),subagent_id]).map_err(sql)?==1)
    }
    fn mark_subagents_gateway_shutdown(&self, owner_pid: i64) -> Result<i64, PersistenceError> {
        Ok(self
            .lock()?
            .execute(
                "UPDATE resumable_subagents SET stop_cause=? WHERE state='running' AND owner_pid=?",
                params![GATEWAY_SHUTDOWN, owner_pid],
            )
            .map_err(sql)? as i64)
    }
    fn apply_subagent_limits(
        &self,
        limits: &SubagentLimits,
        subagent_id: Option<&str>,
        now: Option<f64>,
    ) -> Result<Option<SubagentRecord>, PersistenceError> {
        self.write(|tx| {
            apply(tx, limits, at(now))?;
            match subagent_id {
                Some(id) => get(tx, id),
                None => Ok(None),
            }
        })
    }
    fn claim_subagent(
        &self,
        subagent_id: &str,
        expected_state: SubagentState,
        owner_pid: i64,
        owner_started_at: Option<i64>,
        expected_promised: Option<bool>,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError> {
        Ok(self.lock()?.execute("UPDATE resumable_subagents SET state='claimed',owner_pid=?1,owner_started_at=?2,updated_at=?3,
    record_json=json_set(record_json,'$.auto_promised',json('false')) WHERE subagent_id=?4 AND state=?5 AND
    (?6 IS NULL OR COALESCE(json_extract(record_json,'$.auto_promised'),0)=?6)",
    params![owner_pid,owner_started_at,at(now),subagent_id,expected_state.as_str(),expected_promised]).map_err(sql)?==1)
    }
    fn hand_back_subagent(
        &self,
        subagent_id: &str,
        state: SubagentState,
        promised: Option<bool>,
        owner_pid: Option<i64>,
    ) -> Result<(), PersistenceError> {
        self.write(|tx|{
    let Some(r)=get(tx,subagent_id)? else {return Ok(());};
    if r.state!=Claimed || (owner_pid.is_some() && r.owner_pid!=owner_pid) {return Ok(());}
    if let Some(cancel)=r.document.get("auto_cancel").filter(|v|v.is_object()) {
        let target=text(cancel,"state")?.parse().map_err(refusal)?;
        mark(tx,subagent_id,Some(target),text(cancel,"note")?,target==Stopped,now_epoch())?;
    } else {
        tx.execute("UPDATE resumable_subagents SET state=?1,record_json=json_remove(CASE WHEN ?2 IS NULL THEN record_json
            ELSE json_set(record_json,'$.auto_promised',json(?2)) END,'$.auto_claim') WHERE subagent_id=?3",
            params![state.as_str(),promised.map(|v|v.to_string()),subagent_id]).map_err(sql)?;
    }
    Ok(())
})
    }
    fn note_subagent(
        &self,
        subagent_id: &str,
        note: &str,
        state: Option<SubagentState>,
        from_states: &[SubagentState],
        unpin: bool,
        unstarted_claim: bool,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError> {
        self.write(|tx| {
            let Some(r) = get(tx, subagent_id)? else {
                return Ok(false);
            };
            if !(from_states.contains(&r.state) || unstarted_claim && claim(&r).is_some()) {
                return Ok(false);
            }
            mark(tx, subagent_id, state, note, unpin, at(now))
        })
    }
    fn cancel_expired_subagent(
        &self,
        subagent_id: &str,
        note: &str,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError> {
        expired(&*self.lock()?, subagent_id, note, at(now))
    }
    fn cancel_manual_subagent_claim(
        &self,
        subagent_id: &str,
        state: StopState,
        note: &str,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError> {
        manual(&*self.lock()?, subagent_id, state, note, at(now))
    }
    fn claim_auto_resume(
        &self,
        subagent_id: &str,
        expected_attempts: i64,
        parent_session_id: &SessionId,
        owner_pid: i64,
        owner_started_at: Option<i64>,
        now: Option<f64>,
    ) -> Result<AutoResumeClaim, PersistenceError> {
        self.write(|tx|{
    let declined=AutoResumeClaim{record:None,superseded:None};
    let Some(r)=get(tx,subagent_id)? else {return Ok(declined);};
    if r.state!=Resumable || !r.owed() || r.document.get("auto_off").is_some_and(|v|!v.is_null() && v!=false && v!="")
        || attempts_of(&r)!=expected_attempts || !(0..AUTO_RESUME_MAX_ATTEMPTS).contains(&expected_attempts) {return Ok(declined);}
    let t=at(now);
    if let Some(reason)=superseded(tx,&parent_session_id.0)? {
        mark(tx,subagent_id,Some(Superseded),&reason,false,t)?;
        return Ok(AutoResumeClaim{record:None,superseded:Some(reason)});
    }
    tx.execute("UPDATE resumable_subagents SET state='claimed',owner_pid=?,owner_started_at=?,updated_at=?,
        record_json=json_set(record_json,'$.auto_attempts',?,'$.auto_last_at',?,'$.auto_claim',?) WHERE subagent_id=? AND state='resumable'",
        params![owner_pid,owner_started_at,t,expected_attempts+1,t,parent_session_id.0,subagent_id]).map_err(sql)?;
    Ok(AutoResumeClaim{record:get(tx,subagent_id)?,superseded:None})
})
    }
    fn confirm_auto_start(&self, subagent_id: &str) -> Result<Option<String>, PersistenceError> {
        self.write(|tx| confirm(tx, subagent_id, now_epoch()))
    }
    fn settle_auto_refusal(
        &self,
        subagent_id: &str,
        claimed_at: f64,
        kind: AutoRefusal,
        attempts: i64,
        note: &str,
        owner_pid: i64,
    ) -> Result<(), PersistenceError> {
        self.write(|tx|{
    let Some(r)=get(tx,subagent_id)? else {return Ok(());};
    if r.owner_pid!=Some(owner_pid) || r.document.get("auto_last_at").and_then(Value::as_f64)!=Some(claimed_at)
        || attempts.checked_add(1)!=Some(attempts_of(&r)) {return Ok(());}
    let pending=claim(&r).is_some();
    let mut doc=r.document;
    if pending {
        doc.remove("auto_claim");
        if kind!=AutoRefusal::Cancelled {doc.insert("auto_note".into(),json!(note));}
        if kind==AutoRefusal::Permanent {doc.insert("auto_off".into(),json!(note));}
    }
    if kind!=AutoRefusal::Permanent {doc.insert("auto_attempts".into(),json!(attempts));}
    tx.execute("UPDATE resumable_subagents SET state=CASE WHEN ? THEN 'resumable' ELSE state END,record_json=? WHERE subagent_id=?",
        params![pending,json!(doc).to_string(),subagent_id]).map_err(sql)?;
    Ok(())
})
    }
    fn give_up_auto_resume(
        &self,
        subagent_id: &str,
        reason: &str,
        unit_id: Option<&DelegationId>,
        completion: Option<&GaveUpCompletion>,
        now: Option<f64>,
    ) -> Result<GiveUpOutcome, PersistenceError> {
        self.write(|tx|{
    let t=at(now);
    let unit=unit_id.map(|id|id.0.as_str());
    let Some(r)=get(tx,subagent_id)? else {return Ok(GiveUpOutcome::NotOwed);};
    if !matches!(r.state,Resumable|Expired) || !r.owed() || r.document.get("unit_id").and_then(Value::as_str)!=unit {return Ok(GiveUpOutcome::NotOwed);}
    let route:Option<f64>=tx.query_row("SELECT updated_at FROM async_delegations WHERE delegation_id=?",[unit],|r|r.get(0)).optional().map_err(sql)?;
    if route!=completion.map(|c|c.unit_updated_at) {return Ok(GiveUpOutcome::RouteMoved);}
    if let Some(c)=completion {
        let e=json!(c.event);
        let mut task=json!({});
        for k in ["goal","goals","context","toolsets","role","model","is_batch"] {task[k]=e[k].clone();}
        let count=tx.execute("INSERT INTO async_delegations(delegation_id,origin_session,origin_ui_session_id,parent_session_id,state,
            dispatched_at,completed_at,updated_at,event_json,result_json,delivery_state,delivery_attempts,owner_pid,owner_started_at,task_json,origin_session_id)
            VALUES(?,?,?,?,'failed',?,?,?,?,?,'pending',0,?,?,?,?) ON CONFLICT(delegation_id) DO NOTHING",
            params![text(&e,"delegation_id")?,e["session_key"].as_str().unwrap_or(""),e["origin_ui_session_id"].as_str().unwrap_or(""),
                e["parent_session_id"].as_str(),e["dispatched_at"].as_f64().unwrap_or(t),e["completed_at"].as_f64().unwrap_or(t),t,
                e.to_string(),json!(c.result).to_string(),c.owner_pid,c.owner_started_at,task.to_string(),e["origin_session_id"].as_str().unwrap_or("")]).map_err(sql)?;
        if count!=1 {return Err(refusal("admission_conflict"));}
    }
    tx.execute("UPDATE resumable_subagents SET record_json=json_set(record_json,'$.auto_gave_up',?1,'$.auto_off',?1,'$.auto_note',?1),
        updated_at=?2 WHERE subagent_id=?3",params![reason,t,subagent_id]).map_err(sql)?;
    Ok(if completion.is_some(){GiveUpOutcome::Recorded}else{GiveUpOutcome::NoRoute})
})
    }
    fn supersede_subagents_for_session(
        &self,
        note: &str,
        session_key: &str,
        origin_ui_session_id: &str,
        parent_session_id: &str,
        promised_only: bool,
    ) -> Result<i64, PersistenceError> {
        self.write(|tx|{
    let mut query=tx.prepare(&format!("SELECT {COLS} FROM resumable_subagents WHERE json_extract(record_json,'$.unit_id') IN
        (SELECT delegation_id FROM async_delegations WHERE (?1!='' AND origin_session=?1) OR (?2!='' AND origin_ui_session_id=?2)
        OR (?3!='' AND parent_session_id=?3))")).map_err(sql)?;
    let rows=query.query_map([session_key,origin_ui_session_id,parent_session_id],read).map_err(sql)?.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)?;
    let mut n=0;
    let t=now_epoch();
    for row in rows {
        if promised_only && !row.owed() {continue;}
        let id=&row.subagent_id;
        if row.state==Resumable || claim(&row).is_some() {mark(tx,id,Some(Superseded),note,false,t)?;}
        else if row.state==Claimed {manual(tx,id,StopState::Superseded,note,t)?;}
        else if row.state==Expired && row.owed() {expired(tx,id,note,t)?;}
        else {continue;}
        n+=1;
    }
    Ok(n)
})
    }
    fn dismiss_subagent(
        &self,
        expected: &SubagentRecord,
        note: &str,
        now: Option<f64>,
    ) -> Result<Option<Dismissal>, PersistenceError> {
        self.write(|tx| {
            let id = &expected.subagent_id;
            if get(tx, id)?.as_ref() != Some(expected) {
                return Ok(None);
            }
            let t = at(now);
            if expected.state == Claimed && claim(expected).is_none() {
                return Ok(
                    manual(tx, id, StopState::Stopped, note, t)?.then_some(Dismissal::Recorded)
                );
            }
            if matches!(expected.state, Resumable | Superseded) || claim(expected).is_some() {
                mark(tx, id, Some(Stopped), note, true, t)?;
                return Ok(Some(Dismissal::Dismissed));
            }
            Ok(expired(tx, id, note, t)?.then_some(Dismissal::Dismissed))
        })
    }
}
