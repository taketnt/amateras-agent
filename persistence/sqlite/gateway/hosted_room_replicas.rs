use super::{_hosted_rooms_common::*, _hosted_store::HostedStore};
use crate::persistence::gateway::hosted_rooms::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
fn clock(now: Option<f64>) -> f64 {
    now.unwrap_or_else(crate::cron::jobs_time::now_epoch)
}
use crate::session_rules::hosted_rooms as rules;
const SCHEMA: &str = r#"CREATE TABLE IF NOT EXISTS hosted_room_replicas (
            room_id TEXT PRIMARY KEY, name TEXT NOT NULL, members_json TEXT NOT NULL,
            authority_gateway_id TEXT NOT NULL,
            authority_epoch INTEGER NOT NULL CHECK (authority_epoch >= 1),
            last_seq INTEGER NOT NULL DEFAULT 0 CHECK (last_seq >= 0),
            latest_seq INTEGER NOT NULL DEFAULT 0, event_bytes INTEGER NOT NULL DEFAULT 0,
            created_at REAL NOT NULL, updated_at REAL NOT NULL
        );
CREATE TABLE IF NOT EXISTS hosted_room_replica_events (
            room_id TEXT NOT NULL, seq INTEGER NOT NULL CHECK (seq >= 1), event_id TEXT NOT NULL,
            kind TEXT NOT NULL, actor_json TEXT NOT NULL, authority_epoch INTEGER,
            payload_json TEXT NOT NULL, created_at REAL NOT NULL,
            PRIMARY KEY (room_id, seq)
        )"#;
fn object(v: Value) -> RoomResult<Object> {
    v.as_object()
        .cloned()
        .ok_or_else(|| invalid("expected object"))
}
fn control(c: &Connection, id: &str, kind: &str, e: i64, payload: Value, t: f64) -> RoomResult<()> {
    let (eid, kind, actor, p) = rules::control_event(kind, e, &payload).map_err(invalid)?;
    let bytes = (eid.len() + kind.len() + actor.len() + p.len()) as i64;
    fenced_update(c,"INSERT INTO hosted_room_events(room_id,seq,event_id,kind,actor_json,authority_epoch,payload_json,created_at) SELECT room_id,next_seq,?,?,?,?,?,? FROM hosted_rooms WHERE room_id=? AND disbanded_at IS NULL",params![eid,kind,actor,e,p,t,id],invalid("room unavailable"))?;
    c.execute("UPDATE hosted_rooms SET next_seq=next_seq+1,event_bytes=event_bytes+?,updated_at=? WHERE room_id=?",params![bytes,t,id]).map_err(sql)?;
    Ok(())
}
fn regression() -> HostedRoomError {
    error(
        RoomErrorKind::ReplicaEpochRegressionError,
        "authority regression",
    )
}

pub type SQLiteHostedRoomReplicaRepository = HostedStore;
impl HostedRoomReplicaRepository for HostedStore {
    fn ingest_page(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        room_name: &str,
        members_json: &str,
        page: &ReplicaPage,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        let t = clock(now);
        let g = &page.authority_gateway_id;
        let e = page.authority_epoch;
        rules::validate_members(&serde_json::from_str(members_json).map_err(invalid)?)
            .map_err(invalid)?;
        if e < 1 || page.events.len() > rules::MAX_LOG_LIMIT {
            return Err(invalid("invalid replica page"));
        }
        self.with(placement,true,|c|{
            c.execute_batch(SCHEMA).map_err(sql)?;
            let prev=c.query_row("SELECT authority_gateway_id,authority_epoch,last_seq,latest_seq,event_bytes FROM hosted_room_replicas WHERE room_id=?",[room_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?,r.get::<_,i64>(4)?))).optional().map_err(sql)?;
            if prev.is_none() && c.query_row("SELECT count(*) FROM hosted_room_replicas",[],|r|r.get::<_,i64>(0)).map_err(sql)?>=rules::MAX_REPLICA_ROOMS as i64{return Err(invalid("replica capacity exhausted"))}
            let (old,epoch,last,latest,mut used)=prev.unwrap_or_default();
            if e<epoch || (e==epoch && old!=*g){return Err(regression())}
            let mut cursor=last;
            for raw in &page.events{
                let v=Value::Object(raw.clone());
                let seq=v["seq"].as_i64().ok_or_else(||invalid("invalid sequence"))?;
                if seq<=last{continue}
                if cursor.checked_add(1)!=Some(seq){return Err(error(RoomErrorKind::ReplicaGapError,"replica gap"))}
                let eid=v["event_id"].as_str().ok_or_else(||invalid("event_id"))?;
                let kind=v["kind"].as_str().ok_or_else(||invalid("kind"))?;
                let a=v["actor"].to_string();
                let p=rules::canonical_json(&v["payload"],"payload",rules::MAX_EVENT_JSON_BYTES,false).map_err(invalid)?;
                used=used.saturating_add((eid.len()+kind.len()+a.len()+p.len()) as i64);
                if used>rules::MAX_REPLICA_EVENT_BYTES as i64{return Err(invalid("replica storage exhausted"))}
                c.execute("INSERT INTO hosted_room_replica_events VALUES(?,?,?,?,?,?,?,?)",params![room_id,seq,eid,kind,a,v["authority_epoch"].as_i64(),p,v["created_at"].as_f64().unwrap_or(t)]).map_err(sql)?;
                cursor=seq;
            }
            let high=page.latest_seq.unwrap_or(cursor).max(cursor);
            let update=(e,high)>(epoch,latest);
            let high=if update{high}else{latest.max(cursor)};
            c.execute("INSERT INTO hosted_room_replicas VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?9) ON CONFLICT(room_id) DO UPDATE SET name=CASE WHEN ?10 THEN excluded.name ELSE name END,members_json=CASE WHEN ?10 THEN excluded.members_json ELSE members_json END,authority_gateway_id=excluded.authority_gateway_id,authority_epoch=excluded.authority_epoch,last_seq=excluded.last_seq,latest_seq=excluded.latest_seq,event_bytes=excluded.event_bytes,updated_at=excluded.updated_at",params![room_id,room_name,members_json,g,e,cursor,high,used,t,update]).map_err(sql)?;
            object(json!({"room_id":room_id,"stored_seq":cursor,"ingested":cursor-last,"authority":{"gateway_id":g,"epoch":e},"caught_up":cursor>=high}))
        })
    }

    fn promote_replica(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        local_gateway_id: &str,
        reason: &str,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        self.with(placement,true,|c|{
            let t=clock(now);
            c.execute_batch(SCHEMA).map_err(sql)?;
            let (prev,e,last):(String,i64,i64)=c.query_row("SELECT authority_gateway_id,authority_epoch,last_seq FROM hosted_room_replicas WHERE room_id=?",[room_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(sql)?;
            if prev==local_gateway_id{return Err(invalid("already authoritative"))}
            let target=e.checked_add(1).ok_or_else(||invalid("epoch exhausted"))?;
            fenced_update(c,"INSERT INTO hosted_rooms(room_id,name,members_json,authority_gateway_id,authority_epoch,next_seq,event_bytes,revision,created_at,updated_at) SELECT room_id,name,members_json,?1,?2,last_seq+1,event_bytes,1,?3,?3 FROM hosted_room_replicas WHERE room_id=?4 AND NOT EXISTS(SELECT 1 FROM hosted_room_retired_ids WHERE room_id=?4 UNION ALL SELECT 1 FROM hosted_rooms WHERE room_id=?4)",params![local_gateway_id,target,t,room_id],error(RoomErrorKind::RoomConflictError,"room already exists or retired"))?;
            c.execute("INSERT INTO hosted_room_events(room_id,seq,event_id,kind,actor_json,authority_epoch,payload_json,created_at) SELECT room_id,seq,event_id,kind,actor_json,authority_epoch,payload_json,created_at FROM hosted_room_replica_events WHERE room_id=?",[room_id]).map_err(sql)?;
            control(c,room_id,"claimed",target,json!({"previous_gateway_id":prev,"authority_gateway_id":local_gateway_id,"authority_epoch":target,"promoted_from_replica":true,"reason":reason}),t)?;
            c.execute("DELETE FROM hosted_room_replica_events WHERE room_id=?",[room_id]).map_err(sql)?;
            c.execute("DELETE FROM hosted_room_replicas WHERE room_id=?",[room_id]).map_err(sql)?;
            object(json!({"room_id":room_id,"authority_gateway_id":local_gateway_id,"authority_epoch":target,"previous_gateway_id":prev,"previous_epoch":e,"claim_seq":last+1,"latest_seq":last+1}))
        })
    }

    fn demote_room(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        observed_gateway_id: &str,
        observed_epoch: i64,
        local_gateway_id: &str,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        self.with(placement,true,|c|{
            let (g,e):(String,i64)=c.query_row("SELECT authority_gateway_id,authority_epoch FROM hosted_rooms WHERE room_id=? AND disbanded_at IS NULL",[room_id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(sql)?;
            let same=g==observed_gateway_id && e==observed_epoch;
            if !same{
                if e>=observed_epoch || g!=local_gateway_id{return Err(regression())}
                control(c,room_id,"lost",observed_epoch,json!({"previous_gateway_id":g,"authority_gateway_id":observed_gateway_id,"authority_epoch":observed_epoch}),clock(now))?;
                c.execute("UPDATE hosted_rooms SET authority_gateway_id=?,authority_epoch=?,revision=revision+1 WHERE room_id=?",params![observed_gateway_id,observed_epoch,room_id]).map_err(sql)?;
            }
            object(json!({"room_id":room_id,"authority_gateway_id":observed_gateway_id,"authority_epoch":observed_epoch,"idempotent":same}))
        })
    }

    fn replica_state(&self, placement: HostedPlacement, room_id: &str) -> RoomResult<Object> {
        self.with(placement,false,|c|{
            let mut v=c.query_row("SELECT * FROM hosted_room_replicas WHERE room_id=?",[room_id],|r|Ok(json!({"room_id":room_id,"name":r.get::<_,String>("name")?,"members":r.get::<_,String>("members_json")?,"authority":{"gateway_id":r.get::<_,String>("authority_gateway_id")?,"epoch":r.get::<_,i64>("authority_epoch")?},"last_seq":r.get::<_,i64>("last_seq")?,"latest_seq":r.get::<_,i64>("latest_seq")?,"event_bytes":r.get::<_,i64>("event_bytes")?,"created_at":r.get::<_,f64>("created_at")?,"updated_at":r.get::<_,f64>("updated_at")?}))).map_err(sql)?;
            v["members"]=serde_json::from_str(v["members"].as_str().unwrap_or("")).map_err(invalid)?;
            object(v)
        })
    }
}
