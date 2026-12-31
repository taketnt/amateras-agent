use super::{_hosted_rooms_common::*, _hosted_store::HostedStore};
use crate::persistence::gateway::hosted_rooms::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
fn clock(now: Option<f64>) -> f64 {
    now.unwrap_or_else(crate::cron::jobs_time::now_epoch)
}
use crate::session_rules::hosted_tasks as rules;
use std::collections::BTreeMap;
use RoomErrorKind::{
    InvalidTaskTransitionError, LeaseHeldError, StaleLeaseError, StaleTaskError, TaskConflictError,
};
const DDL: &str = r#"CREATE TABLE IF NOT EXISTS hosted_room_driver_tasks (
            room_id TEXT NOT NULL, task_id TEXT NOT NULL, thread_id TEXT NOT NULL, turn_id TEXT NOT NULL,
            source_event_seq INTEGER NOT NULL CHECK (source_event_seq >= 1),
            payload_json TEXT NOT NULL, payload_digest TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN (
                'queued', 'running', 'settled', 'failed', 'cancelled', 'indeterminate', 'deferred', 'stopping')),
            execution_generation INTEGER NOT NULL DEFAULT 0 CHECK (execution_generation >= 0),
            cancel_generation INTEGER NOT NULL DEFAULT 0 CHECK (cancel_generation >= 0),
            run_gateway_id TEXT, run_process_generation TEXT, run_lease_generation INTEGER, cancel_id TEXT,
            settlement_id TEXT, settlement_status TEXT, result_json TEXT, created_at REAL NOT NULL,
            updated_at REAL NOT NULL, started_at REAL, terminal_at REAL, indeterminate_at REAL,
            PRIMARY KEY (room_id, task_id), UNIQUE (room_id, thread_id, turn_id),
            FOREIGN KEY (room_id) REFERENCES hosted_rooms(room_id));
CREATE TABLE IF NOT EXISTS hosted_room_driver_leases (
            room_id TEXT PRIMARY KEY, gateway_id TEXT NOT NULL,
            authority_epoch INTEGER NOT NULL CHECK (authority_epoch >= 1), process_generation TEXT NOT NULL,
            lease_generation INTEGER NOT NULL CHECK (lease_generation >= 1),
            expires_at REAL NOT NULL, acquired_at REAL NOT NULL, updated_at REAL NOT NULL, released_at REAL,
            FOREIGN KEY (room_id) REFERENCES hosted_rooms(room_id));
CREATE INDEX IF NOT EXISTS idx_hosted_room_driver_tasks_status
           ON hosted_room_driver_tasks(room_id, status, source_event_seq, created_at, task_id)"#;
fn rows(c: &Connection, query: &str, args: impl rusqlite::Params) -> RoomResult<Vec<Object>> {
    let mut stmt = c.prepare(query).map_err(sql)?;
    let names: Vec<_> = stmt
        .column_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    let mut it = stmt.query(args).map_err(sql)?;
    let mut out = Vec::new();
    while let Some(row) = it.next().map_err(sql)? {
        let mut o = Object::new();
        for (i, name) in names.iter().enumerate() {
            use rusqlite::types::ValueRef::*;
            let v = match row.get_ref(i).map_err(sql)? {
                Text(s) => json!(std::str::from_utf8(s).map_err(invalid)?),
                Integer(n) => json!(n),
                Real(n) => json!(n),
                Null => Value::Null,
                Blob(_) => return Err(invalid("unexpected binary data")),
            };
            o.insert(name.clone(), v);
        }
        out.push(o);
    }
    Ok(out)
}

fn write<T>(
    s: &HostedStore,
    p: HostedPlacement,
    f: impl FnOnce(&Connection) -> RoomResult<T>,
) -> RoomResult<T> {
    s.with(p, true, |c| {
        c.execute_batch(DDL).map_err(sql)?;
        f(c)
    })
}
fn stale() -> HostedRoomError {
    error(StaleTaskError, "task generation changed")
}
fn active(c: &Connection, id: &str, g: &str, e: i64) -> RoomResult<()> {
    if !c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_rooms WHERE room_id=? AND disbanded_at IS NULL AND authority_gateway_id=? AND authority_epoch=?)",params![id,g,e],|r|r.get::<_,bool>(0)).map_err(sql)?{return Err(error(RoomErrorKind::AuthorityConflictError,"stale authority"))}
    Ok(())
}
fn lease_row(c: &Connection, id: &str) -> RoomResult<Option<(DriverLease, bool)>> {
    c.query_row("SELECT gateway_id,authority_epoch,process_generation,lease_generation,expires_at,released_at IS NOT NULL FROM hosted_room_driver_leases WHERE room_id=?",[id],|r|Ok((DriverLease{room_id:id.into(),gateway_id:r.get(0)?,authority_epoch:r.get(1)?,process_generation:r.get(2)?,lease_generation:r.get(3)?,expires_at:r.get(4)?,reclaimed:false},r.get(5)?))).optional().map_err(sql)
}
fn check(
    c: &Connection,
    l: &DriverLease,
    id: &str,
    t: f64,
    allow_expired: bool,
    release: bool,
) -> RoomResult<(DriverLease, bool)> {
    active(c, id, &l.gateway_id, l.authority_epoch)?;
    let fail = || error(StaleLeaseError, "lease lost");
    let (old, released) = lease_row(c, id)?.ok_or_else(fail)?;
    if id != l.room_id
        || l.gateway_id != old.gateway_id
        || l.authority_epoch != old.authority_epoch
        || l.process_generation != old.process_generation
        || l.lease_generation != old.lease_generation
        || (released && !release)
        || (!allow_expired && old.expires_at <= t)
    {
        return Err(fail());
    }
    Ok((old, released))
}
fn task(mut row: Object) -> RoomResult<Object> {
    let raw = row.remove("payload_json").ok_or_else(stale)?;
    let raw = raw.as_str().ok_or_else(stale)?;
    let (payload, encoded, digest) =
        rules::normalize_task_payload(&serde_json::from_str(raw).map_err(invalid)?)
            .map_err(invalid)?;
    if encoded != raw
        || row["payload_digest"] != digest
        || payload["source_event_seq"] != row["source_event_seq"]
    {
        return Err(error(TaskConflictError, "payload integrity check failed"));
    }
    let mut key = Object::new();
    for k in ["room_id", "task_id", "thread_id", "turn_id"] {
        key.insert(k.into(), row.remove(k).ok_or_else(stale)?);
    }
    row.insert("identity".into(), Value::Object(key));
    row.remove("source_event_seq");
    row.insert("payload".into(), payload);
    let raw = row.remove("result_json").unwrap_or_default();
    row.insert(
        "result".into(),
        serde_json::from_str(raw.as_str().unwrap_or("null")).map_err(invalid)?,
    );
    row.insert("idempotent".into(), json!(false));
    Ok(row)
}
fn get(c: &Connection, i: &HostedTaskIdentity) -> RoomResult<Object> {
    task(rows(c,"SELECT * FROM hosted_room_driver_tasks WHERE room_id=? AND task_id=? AND thread_id=? AND turn_id=?",params![i.room_id(),i.task_id(),i.thread_id(),i.turn_id()])?.pop().ok_or_else(stale)?)
}
fn changed(c: &Connection, i: &HostedTaskIdentity) -> RoomResult<Object> {
    let _ = super::_hosted_work::capture_transition_locked(c, i.room_id());
    get(c, i)
}
fn tasks(c: &Connection, id: &str, status: Option<&str>) -> RoomResult<Vec<Object>> {
    rows(c,"SELECT * FROM hosted_room_driver_tasks WHERE room_id=?1 AND (?2 IS NULL OR status=?2) ORDER BY source_event_seq,created_at,task_id",params![id,status])?.into_iter().map(task).collect()
}
fn replay(mut row: Object) -> RoomResult<Object> {
    row.insert("idempotent".into(), json!(true));
    Ok(row)
}
#[allow(clippy::too_many_arguments)]
fn transition(
    c: &Connection,
    i: &HostedTaskIdentity,
    l: Option<&DriverLease>,
    run: Option<&DriverLease>,
    x: Option<i64>,
    cancel: i64,
    from: &[&str],
    to: &str,
    key: &str,
    result: Option<&Value>,
    t: f64,
    expired: bool,
) -> RoomResult<Object> {
    let row = get(c, i)?;
    let generated =
        x.is_none_or(|n| row["execution_generation"] == n) && row["cancel_generation"] == cancel;
    let raw = result.map(Value::to_string);
    if raw
        .as_ref()
        .is_some_and(|s| s.len() > rules::MAX_RESULT_JSON_BYTES)
    {
        return Err(invalid("task result too large"));
    }
    if row["status"] == to
        && match to {
            "settled" | "failed" => row["settlement_id"] == key && result == Some(&row["result"]),
            "cancelled" | "stopping" => row["cancel_id"] == key,
            "deferred" => generated && result == Some(&row["result"]),
            "queued" => run.is_some() && generated && row["run_gateway_id"].is_null(),
            _ => false,
        }
    {
        return replay(row);
    }
    if let Some(l) = l {
        check(c, l, i.room_id(), t, expired, false)?;
    }
    if !generated || !from.iter().any(|s| row["status"] == *s) {
        return Err(stale());
    }
    if let Some(r) = run {
        if r.room_id != i.room_id()
            || row["run_gateway_id"] != r.gateway_id
            || row["run_process_generation"] != r.process_generation
            || row["run_lease_generation"] != r.lease_generation
        {
            return Err(stale());
        }
    }
    let extra=match to{
        "queued"=>",run_gateway_id=NULL,run_process_generation=NULL,run_lease_generation=NULL,started_at=NULL,terminal_at=NULL,indeterminate_at=NULL,result_json=NULL",
        "indeterminate"=>",indeterminate_at=?2,started_at=coalesce(started_at,?2),result_json=NULL,terminal_at=NULL",
        "settled"|"failed"=>",settlement_status=?1,settlement_id=?3,result_json=?4,terminal_at=?2",
        "deferred"=>",result_json=?4,terminal_at=?2",
        "stopping"=>",cancel_generation=cancel_generation+1,cancel_id=?3",
        "cancelled" if row["status"]=="stopping" && row["cancel_id"]==key=>",terminal_at=?2",
        "cancelled" if row["status"]!="stopping"=>",terminal_at=?2,cancel_generation=cancel_generation+1,cancel_id=?3,result_json=NULL",
        _=>return Err(stale())
    };
    fenced_update(c,&format!("UPDATE hosted_room_driver_tasks SET status=?1,updated_at=?2{extra} WHERE room_id=?5 AND task_id=?6 AND cancel_generation=?7 AND execution_generation=?8 AND status=?9"),params![to,t,key,raw,i.room_id(),i.task_id(),cancel,row["execution_generation"].as_i64(),row["status"].as_str()],stale())?;
    changed(c, i)
}

pub type SQLiteHostedRoomDriverRepository = HostedStore;
impl HostedRoomDriverRepository for HostedStore {
    fn acquire_lease(&self, request: AcquireLeaseRequest<'_>) -> RoomResult<DriverLease> {
        let q = request;
        let t = clock(q.now);
        if !q.ttl_seconds.is_finite() || q.ttl_seconds <= 0.0 {
            return Err(invalid("invalid lease ttl"));
        }
        write(self, q.placement, |c| {
            active(c, q.room_id, q.gateway_id, q.authority_epoch)?;
            let mut generation = 1;
            let mut expiry = t + q.ttl_seconds;
            if let Some((l, released)) = lease_row(c, q.room_id)? {
                if !released
                    && l.expires_at > t
                    && l.gateway_id == q.gateway_id
                    && l.authority_epoch == q.authority_epoch
                {
                    if l.process_generation != q.process_generation {
                        return Err(error(LeaseHeldError, "lease held"));
                    }
                    expiry = expiry.max(l.expires_at);
                    c.execute("UPDATE hosted_room_driver_leases SET expires_at=?,updated_at=? WHERE room_id=?",params![expiry,t,q.room_id]).map_err(sql)?;
                    return Ok(DriverLease {
                        expires_at: expiry,
                        ..l
                    });
                }
                generation = l.lease_generation.checked_add(1).ok_or_else(stale)?;
            }
            c.execute("INSERT OR REPLACE INTO hosted_room_driver_leases(room_id,gateway_id,authority_epoch,process_generation,lease_generation,expires_at,acquired_at,updated_at,released_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?7,NULL)",params![q.room_id,q.gateway_id,q.authority_epoch,q.process_generation,generation,expiry,t]).map_err(sql)?;
            Ok(DriverLease {
                room_id: q.room_id.into(),
                gateway_id: q.gateway_id.into(),
                authority_epoch: q.authority_epoch,
                process_generation: q.process_generation.into(),
                lease_generation: generation,
                expires_at: expiry,
                reclaimed: generation > 1,
            })
        })
    }

    fn renew_lease(
        &self,
        lease: &DriverLease,
        placement: HostedPlacement,
        ttl_seconds: f64,
        now: Option<f64>,
    ) -> RoomResult<DriverLease> {
        write(self, placement, |c| {
            let t = clock(now);
            let (mut old, _) = check(c, lease, &lease.room_id, t, false, false)?;
            if !ttl_seconds.is_finite() || ttl_seconds <= 0.0 {
                return Err(invalid("invalid lease ttl"));
            }
            old.expires_at = old.expires_at.max(t + ttl_seconds);
            c.execute(
                "UPDATE hosted_room_driver_leases SET expires_at=?,updated_at=? WHERE room_id=?",
                params![old.expires_at, t, lease.room_id],
            )
            .map_err(sql)?;
            Ok(old)
        })
    }

    fn release_lease(
        &self,
        lease: &DriverLease,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<LeaseRelease> {
        write(self, placement, |c| {
            let t = clock(now);
            let (mut old, idempotent) = check(c, lease, &lease.room_id, t, true, true)?;
            if !idempotent {
                fenced_update(c,"UPDATE hosted_room_driver_leases SET expires_at=?1,updated_at=?1,released_at=?1 WHERE room_id=?2 AND NOT EXISTS(SELECT 1 FROM hosted_room_driver_tasks WHERE room_id=?2 AND status='running')",params![t,lease.room_id],error(InvalidTaskTransitionError,"running task"))?;
                old.expires_at = t;
            }
            Ok(LeaseRelease {
                lease: old,
                idempotent,
            })
        })
    }

    fn admit_task(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
        payload: &Object,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        write(self, placement, |c| {
            let i = identity;
            let t = clock(now);
            let (v, p, d) = rules::normalize_task_payload(&json!(payload)).map_err(invalid)?;
            if !c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_rooms WHERE room_id=? AND disbanded_at IS NULL)",[i.room_id()],|r|r.get::<_,bool>(0)).map_err(sql)?{return Err(invalid("inactive room"))}
            let inserted=c.execute("INSERT OR IGNORE INTO hosted_room_driver_tasks(room_id,task_id,thread_id,turn_id,source_event_seq,payload_json,payload_digest,status,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,'queued',?8,?8)",params![i.room_id(),i.task_id(),i.thread_id(),i.turn_id(),v["source_event_seq"].as_i64(),p,d,t]).map_err(sql)?;
            if inserted == 1 {
                return changed(c, i);
            }
            let row = get(c, i).map_err(|_| error(TaskConflictError, "task identity conflict"))?;
            if row["payload"] != v {
                return Err(error(TaskConflictError, "task payload conflict"));
            }
            replay(row)
        })
    }

    fn start_task(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        placement: HostedPlacement,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<TaskAttempt> {
        write(self, placement, |c| {
            let i = identity;
            let t = clock(now);
            check(c, lease, i.room_id(), t, false, false)?;
            let row = get(c, i)?;
            let x = row["execution_generation"]
                .as_i64()
                .and_then(|n| n.checked_add(1))
                .ok_or_else(stale)?;
            fenced_update(c,"UPDATE hosted_room_driver_tasks SET status='running',execution_generation=?1,run_gateway_id=?2,run_process_generation=?3,run_lease_generation=?4,started_at=?5,updated_at=?5 WHERE room_id=?6 AND task_id=?7 AND status='queued' AND cancel_generation=?8 AND NOT EXISTS(SELECT 1 FROM hosted_room_driver_tasks WHERE room_id=?6 AND status IN ('running','stopping','indeterminate')) AND task_id=(SELECT task_id FROM hosted_room_driver_tasks WHERE room_id=?6 AND status='queued' ORDER BY source_event_seq,created_at,task_id LIMIT 1)",params![x,lease.gateway_id,lease.process_generation,lease.lease_generation,t,i.room_id(),i.task_id(),expected_cancel_generation],error(InvalidTaskTransitionError,"not next or recovery pending"))?;
            changed(c, i)?;
            Ok(TaskAttempt {
                identity: i.clone(),
                lease: lease.clone(),
                execution_generation: x,
                cancel_generation: expected_cancel_generation,
            })
        })
    }

    fn settle_task(&self, request: SettleTaskRequest<'_>) -> RoomResult<Object> {
        let q = request;
        let a = q.attempt;
        write(self, q.placement, |c| {
            transition(
                c,
                &a.identity,
                Some(&a.lease),
                Some(&a.lease),
                Some(a.execution_generation),
                a.cancel_generation,
                &["running"],
                q.status.as_str(),
                q.settlement_id,
                Some(q.result),
                clock(q.now),
                q.allow_expired_lease,
            )
        })
    }

    fn settle_stopping_task(&self, request: SettleStoppingTaskRequest<'_>) -> RoomResult<Object> {
        let q = request;
        write(self, q.placement, |c| {
            transition(
                c,
                q.identity,
                Some(q.lease),
                None,
                Some(q.expected_execution_generation),
                q.expected_cancel_generation,
                &["stopping"],
                q.status.as_str(),
                q.settlement_id,
                Some(q.result),
                clock(q.now),
                false,
            )
        })
    }

    fn resolve_indeterminate_task(
        &self,
        request: ResolveIndeterminateTaskRequest<'_>,
    ) -> RoomResult<Object> {
        let q = request;
        write(self, q.placement, |c| {
            transition(
                c,
                q.identity,
                Some(q.lease),
                None,
                Some(q.expected_execution_generation),
                q.expected_cancel_generation,
                &["indeterminate"],
                q.status.as_str(),
                q.settlement_id,
                Some(q.result),
                clock(q.now),
                false,
            )
        })
    }

    fn resolve_indeterminate_cancellation(
        &self,
        request: ResolveIndeterminateCancellationRequest<'_>,
    ) -> RoomResult<Object> {
        let q = request;
        write(self, q.placement, |c| {
            transition(
                c,
                q.identity,
                Some(q.lease),
                None,
                Some(q.expected_execution_generation),
                q.expected_cancel_generation,
                &["indeterminate"],
                "cancelled",
                q.cancel_id,
                None,
                clock(q.now),
                false,
            )
        })
    }

    fn requeue_indeterminate_task(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        placement: HostedPlacement,
        expected_execution_generation: i64,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        write(self, placement, |c| {
            transition(
                c,
                identity,
                Some(lease),
                None,
                Some(expected_execution_generation),
                expected_cancel_generation,
                &["indeterminate"],
                "queued",
                "",
                None,
                clock(now),
                false,
            )
        })
    }

    fn defer_indeterminate_task(
        &self,
        request: DeferIndeterminateTaskRequest<'_>,
    ) -> RoomResult<Object> {
        let q = request;
        write(self, q.placement, |c| {
            transition(
                c,
                q.identity,
                Some(q.lease),
                None,
                Some(q.expected_execution_generation),
                q.expected_cancel_generation,
                &["indeterminate"],
                "deferred",
                "",
                Some(&json!({"reason":q.reason,"retryable":true})),
                clock(q.now),
                false,
            )
        })
    }

    fn defer_unconfirmed_stop(
        &self,
        request: DeferUnconfirmedStopRequest<'_>,
    ) -> RoomResult<Object> {
        let q = request;
        write(self, q.placement, |c| {
            transition(
                c,
                q.identity,
                Some(q.lease),
                None,
                Some(q.expected_execution_generation),
                q.expected_cancel_generation,
                &["stopping"],
                "deferred",
                "",
                Some(&json!({"reason":q.reason,"retryable":true})),
                clock(q.now),
                false,
            )
        })
    }

    fn requeue_deferred_task(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        placement: HostedPlacement,
        expected_execution_generation: i64,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        write(self, placement, |c| {
            transition(
                c,
                identity,
                Some(lease),
                None,
                Some(expected_execution_generation),
                expected_cancel_generation,
                &["deferred"],
                "queued",
                "",
                None,
                clock(now),
                false,
            )
        })
    }

    fn reopen_deferred_task(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        placement: HostedPlacement,
        expected_execution_generation: i64,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        write(self, placement, |c| {
            transition(
                c,
                identity,
                Some(lease),
                None,
                Some(expected_execution_generation),
                expected_cancel_generation,
                &["deferred"],
                "indeterminate",
                "",
                None,
                clock(now),
                false,
            )
        })
    }

    fn mark_attempt_indeterminate(
        &self,
        attempt: &TaskAttempt,
        lease: &DriverLease,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<()> {
        write(self, placement, |c| {
            transition(
                c,
                &attempt.identity,
                Some(lease),
                Some(&attempt.lease),
                Some(attempt.execution_generation),
                attempt.cancel_generation,
                &["running"],
                "indeterminate",
                "",
                None,
                clock(now),
                false,
            )
            .map(|_| ())
        })
    }

    fn requeue_not_admitted_task(
        &self,
        attempt: &TaskAttempt,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        write(self, placement, |c| {
            transition(
                c,
                &attempt.identity,
                Some(&attempt.lease),
                Some(&attempt.lease),
                Some(attempt.execution_generation),
                attempt.cancel_generation,
                &["running"],
                "queued",
                "",
                None,
                clock(now),
                false,
            )
        })
    }

    fn cancel_task(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
        cancel_id: &str,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        write(self, placement, |c| {
            transition(
                c,
                identity,
                None,
                None,
                None,
                expected_cancel_generation,
                &["queued", "deferred"],
                "cancelled",
                cancel_id,
                None,
                clock(now),
                false,
            )
        })
    }

    fn begin_task_cancel(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
        cancel_id: &str,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        write(self, placement, |c| {
            transition(
                c,
                identity,
                None,
                None,
                None,
                expected_cancel_generation,
                &["running", "indeterminate"],
                "stopping",
                cancel_id,
                None,
                clock(now),
                false,
            )
        })
    }

    fn complete_task_cancel(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
        cancel_id: &str,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        write(self, placement, |c| {
            transition(
                c,
                identity,
                None,
                None,
                None,
                expected_cancel_generation,
                &["stopping"],
                "cancelled",
                cancel_id,
                None,
                clock(now),
                false,
            )
        })
    }

    fn recover_room(
        &self,
        lease: &DriverLease,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<RoomRecovery> {
        write(self, placement, |c| {
            let t = clock(now);
            let l = lease;
            check(c, l, &l.room_id, t, false, false)?;
            c.execute("UPDATE hosted_room_driver_tasks SET status='indeterminate',indeterminate_at=?1,updated_at=?1 WHERE room_id=?2 AND status='running' AND NOT(run_gateway_id IS ?3 AND run_process_generation IS ?4 AND run_lease_generation IS ?5)",params![t,l.room_id,l.gateway_id,l.process_generation,l.lease_generation]).map_err(sql)?;
            let _ = super::_hosted_work::capture_transition_locked(c, &l.room_id);
            let ids = |status: &str| -> RoomResult<Vec<HostedTaskIdentity>> {
                rows(c,"SELECT task_id,thread_id,turn_id FROM hosted_room_driver_tasks WHERE room_id=? AND status=? ORDER BY source_event_seq,created_at,task_id",params![l.room_id,status])?.into_iter().map(|v|HostedTaskIdentity::new(&l.room_id,v["task_id"].as_str().unwrap_or(""),v["thread_id"].as_str().unwrap_or(""),v["turn_id"].as_str().unwrap_or(""))).collect()
            };
            Ok(RoomRecovery {
                queued: ids("queued")?,
                indeterminate: ids("indeterminate")?,
            })
        })
    }

    fn prune_published_terminal_tasks(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        now: Option<f64>,
        retention_seconds: f64,
        retain: i64,
    ) -> RoomResult<i64> {
        write(self, placement, |c| {
            if !table_exists(c, "hosted_room_policy_publications")? {
                return Ok(0);
            }
            Ok(c.execute("DELETE FROM hosted_room_driver_tasks WHERE room_id=?1 AND task_id IN (SELECT task_id FROM (SELECT t.task_id,t.terminal_at,row_number() OVER(ORDER BY t.terminal_at DESC,t.task_id) AS rn FROM hosted_room_driver_tasks t WHERE t.room_id=?1 AND t.status IN ('settled','failed','cancelled') AND EXISTS(SELECT 1 FROM hosted_room_policy_publications p WHERE p.room_id=t.room_id AND p.task_id=t.task_id AND p.kind IN ('turn.settled','turn.failed','turn.cancelled'))) WHERE rn>?2 OR terminal_at<=?3 LIMIT ?4)",params![room_id,retain.max(0),clock(now)-retention_seconds.max(0.0),rules::MAX_TASK_PRUNE_BATCH as i64]).map_err(sql)? as i64)
        })
    }

    fn get_task(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
    ) -> RoomResult<Object> {
        self.with(placement, false, |c| get(c, identity))
    }

    fn list_tasks(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        status: Option<TaskStatus>,
    ) -> RoomResult<Vec<Object>> {
        self.with(placement, false, |c| {
            tasks(c, room_id, status.map(|s| s.as_str()))
        })
    }

    fn task_by_id(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        task_id: &str,
    ) -> RoomResult<Option<Object>> {
        self.with(placement, false, |c| {
            rows(
                c,
                "SELECT * FROM hosted_room_driver_tasks WHERE room_id=? AND task_id=?",
                params![room_id, task_id],
            )?
            .pop()
            .map(task)
            .transpose()
        })
    }

    fn unpublished_tasks(
        &self,
        placement: HostedPlacement,
        room_id: &str,
    ) -> RoomResult<Vec<Object>> {
        self.with(placement,false,|c|{
            let missing=if table_exists(c,"hosted_room_policy_publications")?{"AND NOT EXISTS(SELECT 1 FROM hosted_room_policy_publications p WHERE p.room_id=t.room_id AND p.task_id=t.task_id AND ((t.status='deferred' AND p.kind='turn.deferred' AND p.execution_generation=t.execution_generation) OR (t.status!='deferred' AND p.kind IN ('turn.settled','turn.failed','turn.cancelled'))))"}else{""};
            rows(c,&format!("SELECT t.* FROM hosted_room_driver_tasks t WHERE room_id=? AND status IN ('deferred','settled','failed','cancelled') {missing} ORDER BY source_event_seq,created_at,task_id"),[room_id])?.into_iter().map(task).collect()
        })
    }

    fn room_task_summary(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        statuses: &[String],
    ) -> RoomResult<TaskSummary> {
        self.with(placement, false, |c| {
            let mut counts = BTreeMap::new();
            let mut result = vec![];
            for row in tasks(c, room_id, None)? {
                let s = row["status"].as_str().ok_or_else(stale)?.to_string();
                *counts.entry(s.clone()).or_insert(0) += 1;
                if statuses.contains(&s) {
                    result.push(row)
                }
            }
            Ok((counts, result))
        })
    }

    fn room_change_rows(
        &self,
        placement: HostedPlacement,
        statuses: &[String],
        room_id: Option<&str>,
    ) -> RoomResult<BTreeMap<String, RoomChangeRows>> {
        self.with(placement,false,|c|{
            let mut result=BTreeMap::new();
            for v in rows(c,"SELECT room_id,next_seq,revision FROM hosted_rooms WHERE disbanded_at IS NULL AND (?1 IS NULL OR room_id=?1)",[room_id])?{
                let id=v["room_id"].as_str().ok_or_else(stale)?;
                let mut tasks=vec![];
                if table_exists(c,"hosted_room_driver_tasks")? {
                    for row in rows(c,"SELECT task_id,status,execution_generation,cancel_generation FROM hosted_room_driver_tasks WHERE room_id=? ORDER BY task_id",[id])?{
                        let status=row["status"].as_str().ok_or_else(stale)?.to_string();
                        if statuses.contains(&status){tasks.push((row["task_id"].as_str().ok_or_else(stale)?.into(),status,row["execution_generation"].as_i64().ok_or_else(stale)?,row["cancel_generation"].as_i64().ok_or_else(stale)?));}
                    }
                }
                result.insert(id.into(),RoomChangeRows{next_seq:v["next_seq"].as_i64().ok_or_else(stale)?,revision:v["revision"].as_i64().ok_or_else(stale)?,tasks});
            }
            Ok(result)
        })
    }

    fn get_task_for_turn(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
    ) -> RoomResult<Option<Object>> {
        self.with(placement,false,|c|rows(c,"SELECT * FROM hosted_room_driver_tasks WHERE room_id=? AND thread_id=? AND turn_id=?",params![identity.room_id(),identity.thread_id(),identity.turn_id()])?.pop().map(task).transpose())
    }
}

pub const ORDERED_TASK_COLUMN_ORDER: &[&str] = &[
    "room_id",
    "task_id",
    "thread_id",
    "turn_id",
    "source_event_seq",
    "payload_json",
    "payload_digest",
    "status",
    "execution_generation",
    "cancel_generation",
    "run_gateway_id",
    "run_process_generation",
    "run_lease_generation",
    "cancel_id",
    "settlement_id",
    "settlement_status",
    "result_json",
    "created_at",
    "updated_at",
    "started_at",
    "terminal_at",
    "indeterminate_at",
];
