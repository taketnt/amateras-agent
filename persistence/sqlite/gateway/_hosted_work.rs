//! Work evidence is never sufficient to authorize or resume execution.
use super::_hosted_rooms_common::*;
use crate::{
    persistence::gateway::hosted_rooms::{RoomErrorKind, RoomResult},
    session_rules::hosted_rooms as rules,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub fn read_history_locked(
    c: &Connection,
    id: &str,
    gateway: &str,
    epoch: i64,
) -> RoomResult<Value> {
    let bad = || {
        error(
            RoomErrorKind::AuthorityHistoryError,
            "invalid authority lineage",
        )
    };
    let mut s=c.prepare("SELECT seq,authority_epoch,actor_json,payload_json FROM hosted_room_events WHERE room_id=? AND kind IN ('authority.claimed','authority.lost') ORDER BY seq LIMIT ?").map_err(sql)?;
    let mut rows = s
        .query(params![id, rules::MAX_AUTHORITY_SPANS as i64])
        .map_err(sql)?;
    let mut history = Vec::<Value>::new();
    while let Some(r) = rows.next().map_err(sql)? {
        let actor: Value =
            serde_json::from_str(&r.get::<_, String>(2).map_err(sql)?).map_err(invalid)?;
        let payload: Value =
            serde_json::from_str(&r.get::<_, String>(3).map_err(sql)?).map_err(invalid)?;
        if history.is_empty() {
            if payload["previous_gateway_id"] == "legacy" {
                return Ok(Value::Null);
            }
            history
                .push(json!({"gateway_id":payload["previous_gateway_id"],"epoch":1,"from_seq":0}));
        }
        let target = history.len() as i64 + 1;
        if actor != json!({"kind":"system","id":"authority-control"})
            || payload["previous_gateway_id"] != history.last().unwrap()["gateway_id"]
            || payload["authority_epoch"] != target
            || r.get::<_, i64>(1).map_err(sql)? != target
        {
            return Err(bad());
        }
        history.push(json!({"gateway_id":payload["authority_gateway_id"],"epoch":target,"from_seq":r.get::<_,i64>(0).map_err(sql)?}));
    }
    if history.is_empty() && epoch == 1 {
        return Ok(Value::Null);
    }
    let history = json!(history);
    rules::validate_history(&history, gateway, epoch).map_err(|_| bad())?;
    Ok(history)
}

pub fn history_anchor(c: &Connection, id: &str, seq: i64) -> RoomResult<String> {
    if seq == 0 {
        return Ok(rules::digest(&json!([])));
    }
    let (eid,kind,actor,epoch,payload,t):(String,String,String,Option<i64>,String,f64)=c.query_row("SELECT event_id,kind,actor_json,authority_epoch,payload_json,created_at FROM hosted_room_events WHERE room_id=? AND seq=?",params![id,seq],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).map_err(sql)?;
    Ok(rules::digest(&json!([
        seq,
        eid,
        kind,
        serde_json::from_str::<Value>(&actor).map_err(invalid)?,
        epoch,
        serde_json::from_str::<Value>(&payload).map_err(invalid)?,
        t
    ])))
}

pub fn capture_locked(
    c: &Connection,
    id: &str,
    gateway: &str,
    through: Option<i64>,
) -> RoomResult<Value> {
    if c.is_autocommit() {
        return Err(invalid("capture requires a transaction"));
    }
    c.execute_batch("CREATE TABLE IF NOT EXISTS hosted_room_work_records_source(
        room_id TEXT NOT NULL, revision INTEGER NOT NULL, digest TEXT NOT NULL, record_json TEXT NOT NULL,
        producer_gateway_id TEXT NOT NULL, producer_epoch INTEGER NOT NULL,
        disposition TEXT NOT NULL CHECK(disposition IN ('current','superseded_authority','historical','invalid')),
        PRIMARY KEY(room_id,producer_gateway_id,producer_epoch),
        FOREIGN KEY(room_id) REFERENCES hosted_rooms(room_id) ON DELETE CASCADE)").map_err(sql)?;
    let (e,seq,roster):(i64,i64,String)=c.query_row("SELECT authority_epoch,next_seq-1,members_json FROM hosted_rooms WHERE room_id=? AND authority_gateway_id=? AND disbanded_at IS NULL",params![id,gateway],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(sql)?;
    if through.is_some_and(|n| seq > n) {
        return Err(invalid("history delivery must precede work records"));
    }
    let members: Value = serde_json::from_str(&roster).map_err(invalid)?;
    let reason = if !table_exists(c, "hosted_room_driver_tasks")? {
        Some("task_store_missing")
    } else if c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM hosted_room_driver_tasks WHERE room_id=?)",
            [id],
            |r| r.get::<_, bool>(0),
        )
        .map_err(sql)?
    {
        Some("unsupported_task")
    } else {
        None
    };
    let (stop,raw):(i64,String)=c.query_row("SELECT seq,payload_json FROM hosted_room_events WHERE room_id=? AND kind='room.stop_requested' ORDER BY seq DESC LIMIT 1",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(sql)?.unwrap_or((0,"{}".into()));
    let mut record = json!({"version":if e==1{1}else{2},"room_id":id,"home_install_id":gateway,
        "authority":{"gateway_id":gateway,"epoch":e},"roster_sha256":rules::roster_digest(&members).map_err(invalid)?,
        "history":{"seq":seq,"event_sha256":history_anchor(c,id,seq)?},
        "availability":if reason.is_some(){"unavailable"}else{"available"},"reason":reason,
        "tasks":[],"receipts":[],"limitations":rules::LIMITATIONS,
        "stop":{"closing":false,"revocation_complete":false,"seq":stop,"cancel_id":serde_json::from_str::<Value>(&raw).map_err(invalid)?["cancel_id"]}});
    if e > 1 {
        let history = read_history_locked(c, id, gateway, e)?;
        if history.is_null() {
            return Err(invalid("lineage unavailable"));
        }
        let spans = rules::validate_history(&history, gateway, e).map_err(invalid)?;
        let mut s=c.prepare("SELECT seq,authority_epoch,actor_json,kind FROM hosted_room_events WHERE room_id=? ORDER BY seq").map_err(sql)?;
        let mut rows = s.query([id]).map_err(sql)?;
        let mut count = 0;
        while let Some(r) = rows.next().map_err(sql)? {
            count += 1;
            let span = rules::at_sequence(&spans, count).map_err(invalid)?;
            let actor: Value =
                serde_json::from_str(&r.get::<_, String>(2).map_err(sql)?).map_err(invalid)?;
            if r.get::<_, i64>(0).map_err(sql)? != count
                || r.get::<_, i64>(1).map_err(sql)? != span.epoch
                || (actor["kind"] == "gateway" && actor["id"] != span.gateway_id)
                || matches!(
                    r.get::<_, String>(3).map_err(sql)?.as_str(),
                    "authority.claimed" | "authority.lost"
                ) != (span.epoch > 1 && count == span.from_seq)
            {
                return Err(invalid("invalid event prefix"));
            }
        }
        if count != seq {
            return Err(invalid("incomplete lineage"));
        }
        record["lineage_sha256"] = json!(rules::digest(&history));
        record["incompleteness"] = json!(["prior_authority_work_unknown"]);
    }
    let digest = rules::digest(&record);
    let prev=c.query_row("SELECT revision,digest,record_json,disposition FROM hosted_room_work_records_source WHERE room_id=? AND producer_gateway_id=? AND producer_epoch=?",params![id,gateway,e],|r|Ok(json!({"room_id":id,"producer_gateway_id":gateway,"producer_epoch":e,"revision":r.get::<_,i64>(0)?,"digest":r.get::<_,String>(1)?,"record_json":r.get::<_,String>(2)?,"disposition":r.get::<_,String>(3)?}))).optional().map_err(sql)?;
    let revision = if let Some(row) = prev {
        let old = rules::validate_stored(&row).map_err(invalid)?;
        if old["digest"] == digest {
            return Ok(old);
        }
        old["revision"]
            .as_i64()
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| invalid("invalid revision"))?
    } else {
        1
    };
    record["revision"] = json!(revision);
    record["digest"] = json!(digest);
    rules::validate(&record).map_err(invalid)?;
    rules::validate_roster(&record, &members).map_err(invalid)?;
    let encoded = record.to_string();
    let (rows,bytes):(i64,i64)=c.query_row("SELECT count(*),COALESCE(sum(length(CAST(record_json AS BLOB))+length(room_id)+length(producer_gateway_id)+128),0) FROM hosted_room_work_records_source WHERE NOT(room_id=? AND producer_gateway_id=? AND producer_epoch=?)",params![id,gateway,e],|r|Ok((r.get(0)?,r.get(1)?))).map_err(sql)?;
    if rows >= rules::MAX_STORE_ROWS as i64
        || encoded.len() > rules::MAX_BYTES
        || bytes as usize + encoded.len() + id.len() + gateway.len() + 128 > rules::MAX_STORE_BYTES
    {
        return Err(invalid("work record capacity exceeded"));
    }
    c.execute("INSERT INTO hosted_room_work_records_source(room_id,revision,digest,record_json,producer_gateway_id,producer_epoch,disposition) VALUES(?,?,?,?,?,?,'current') ON CONFLICT(room_id,producer_gateway_id,producer_epoch) DO UPDATE SET revision=excluded.revision,digest=excluded.digest,record_json=excluded.record_json,disposition='current'",params![id,revision,digest,encoded,gateway,e]).map_err(sql)?;
    Ok(record)
}

pub fn capture_transition_locked(c: &Connection, id: &str) -> RoomResult<Option<Value>> {
    let Some(gateway)=c.query_row("SELECT authority_gateway_id FROM hosted_rooms WHERE room_id=? AND disbanded_at IS NULL",[id],|r|r.get::<_,String>(0)).optional().map_err(sql)? else{return Ok(None)};
    c.execute_batch("SAVEPOINT work_transition_capture")
        .map_err(sql)?;
    let result = capture_locked(c, id, &gateway, None);
    if result.is_err() {
        c.execute_batch("ROLLBACK TO work_transition_capture")
            .map_err(sql)?;
    }
    c.execute_batch("RELEASE work_transition_capture")
        .map_err(sql)?;
    result.map(Some)
}
