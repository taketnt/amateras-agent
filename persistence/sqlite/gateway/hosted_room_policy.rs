use super::{_hosted_rooms_common::*, _hosted_store::HostedStore};
use crate::persistence::gateway::hosted_rooms::*;
use crate::session_rules::hosted_tasks::{seen_through, validate_task_input};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const MAX_ACTIVE_POLICY_EVENTS: i64 = 64;
pub const MAX_ACTIVE_RETRY_RECEIPTS: i64 = 64;
pub const MAX_THREAD_TRANSCRIPT_EVENTS: i64 = 24;
const DDL: &str = r#"CREATE TABLE IF NOT EXISTS hosted_room_policy_capacity (
        singleton INTEGER PRIMARY KEY CHECK(singleton=1), max_active_events INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS hosted_room_policy_cursors (
        room_id TEXT PRIMARY KEY, through_seq INTEGER NOT NULL DEFAULT 0,
        stopped_through_seq INTEGER NOT NULL DEFAULT 0, updated_at REAL NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS hosted_room_policy_threads (
        room_id TEXT NOT NULL, thread_id TEXT NOT NULL, discussion_event_id TEXT NOT NULL,
        latest_user_seq INTEGER NOT NULL, completed INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY(room_id, thread_id));
CREATE INDEX IF NOT EXISTS idx_hosted_room_policy_pending
        ON hosted_room_policy_threads(room_id, completed, latest_user_seq, thread_id);
CREATE TABLE IF NOT EXISTS hosted_room_policy_events (
        room_id TEXT NOT NULL, thread_id TEXT NOT NULL, discussion_event_id TEXT NOT NULL,
        seq INTEGER NOT NULL, event_json TEXT NOT NULL, PRIMARY KEY(room_id, seq));
CREATE INDEX IF NOT EXISTS idx_hosted_room_policy_events_active
        ON hosted_room_policy_events(room_id, discussion_event_id, seq);
CREATE TABLE IF NOT EXISTS hosted_room_policy_watermarks (
        room_id TEXT NOT NULL, thread_id TEXT NOT NULL, member_id TEXT NOT NULL,
        seen_through_seq INTEGER NOT NULL, PRIMARY KEY(room_id, thread_id, member_id));
CREATE TABLE IF NOT EXISTS hosted_room_policy_publications (
        room_id TEXT NOT NULL, task_id TEXT NOT NULL, kind TEXT NOT NULL,
        execution_generation INTEGER NOT NULL DEFAULT 0, seq INTEGER NOT NULL,
        PRIMARY KEY(room_id, task_id, kind, execution_generation));
CREATE TABLE IF NOT EXISTS hosted_room_policy_transcript (
        room_id TEXT NOT NULL, thread_id TEXT NOT NULL, seq INTEGER NOT NULL,
        kind TEXT NOT NULL, settled_seq INTEGER, PRIMARY KEY(room_id, thread_id, seq));
CREATE TABLE IF NOT EXISTS hosted_room_policy_transcript_state (
        room_id TEXT PRIMARY KEY, schema_version INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS idx_hosted_room_user_thread
       ON hosted_room_events(room_id, json_extract(payload_json, '$.thread_id'), seq)
       WHERE kind='message.user'"#;
fn fail() -> HostedRoomError {
    error(
        RoomErrorKind::PolicyProjectionError,
        "invalid or unbounded room policy projection",
    )
}
fn init(c: &Connection, cap: i64) -> RoomResult<i64> {
    if cap <= 0 {
        return Err(fail());
    }
    c.execute_batch(DDL).map_err(sql)?;
    c.query_row("INSERT INTO hosted_room_policy_capacity VALUES(1,?) ON CONFLICT(singleton) DO UPDATE SET max_active_events=max(max_active_events,excluded.max_active_events) RETURNING max_active_events",[cap],|r|r.get(0)).map_err(sql)
}
fn event(c: &Connection, id: &str, n: i64) -> RoomResult<Value> {
    let mut v=c.query_row("SELECT event_id,kind,actor_json,authority_epoch,payload_json,created_at FROM hosted_room_events WHERE room_id=? AND seq=?",params![id,n],|r|Ok(json!({"room_id":id,"seq":n,"event_id":r.get::<_,String>(0)?,"kind":r.get::<_,String>(1)?,"actor":r.get::<_,String>(2)?,"authority_epoch":r.get::<_,Option<i64>>(3)?,"payload":r.get::<_,String>(4)?,"created_at":r.get::<_,f64>(5)?,"idempotent":false}))).optional().map_err(sql)?.ok_or_else(fail)?;
    for k in ["payload", "actor"] {
        v[k] = serde_json::from_str(v[k].as_str().ok_or_else(fail)?).map_err(invalid)?;
    }
    Ok(v)
}
fn seqs(c: &Connection, query: &str, args: impl rusqlite::Params) -> RoomResult<Vec<i64>> {
    let mut s = c.prepare(query).map_err(sql)?;
    let rows = s.query_map(args, |r| r.get(0)).map_err(sql)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql)
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn transcript(
    c: &Connection,
    id: &str,
    thread: &str,
    n: i64,
    kind: &str,
    settled: Option<i64>,
) -> RoomResult<()> {
    c.execute("INSERT INTO hosted_room_policy_transcript VALUES(?,?,?,?,?) ON CONFLICT(room_id,thread_id,seq) DO UPDATE SET settled_seq=coalesce(excluded.settled_seq,settled_seq)",params![id,thread,n,kind,settled]).map_err(sql)?;
    if matches!(kind, "message.member" | "message.user") {
        c.execute("DELETE FROM hosted_room_policy_transcript WHERE room_id=?1 AND thread_id=?2 AND seq<(SELECT seq FROM hosted_room_policy_transcript WHERE room_id=?1 AND thread_id=?2 AND kind IN ('message.user','message.member') ORDER BY seq DESC LIMIT 1 OFFSET ?3)",params![id,thread,MAX_THREAD_TRANSCRIPT_EVENTS-1]).map_err(sql)?;
    }
    Ok(())
}
fn apply(c: &Connection, id: &str, n: i64, v: &Value) -> RoomResult<()> {
    let p = &v["payload"];
    let k = field(v, "kind");
    let thread = field(p, "thread_id");
    let discussion = if k == "message.user" {
        field(v, "event_id")
    } else {
        field(p, "discussion_event_id")
    };
    match k {
        "room.stop_requested" => {
            c.execute("UPDATE hosted_room_policy_cursors SET stopped_through_seq=max(stopped_through_seq,?) WHERE room_id=?",params![n,id]).map_err(sql)?;
            return Ok(());
        }
        "room.activity" => {
            c.execute(
                "DELETE FROM hosted_room_policy_events WHERE room_id=? AND discussion_event_id=?",
                params![id, discussion],
            )
            .map_err(sql)?;
            c.execute("DELETE FROM hosted_room_policy_threads WHERE room_id=? AND thread_id=? AND discussion_event_id=?",params![id,thread,discussion]).map_err(sql)?;
            return Ok(());
        }
        "room.continued" => {
            let Some(source)=c.query_row("SELECT seq FROM hosted_room_events WHERE room_id=? AND event_id=? AND kind='message.user'",params![id,discussion],|r|r.get::<_,i64>(0)).optional().map_err(sql)? else{return Ok(())};
            let first = event(c, id, source)?;
            let original = field(&first["payload"], "thread_id");
            if c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_events WHERE room_id=? AND kind='message.user' AND seq>? AND seq<=? AND json_extract(payload_json,'$.thread_id')=?)",params![id,source,n,original],|r|r.get::<_,bool>(0)).map_err(sql)?{return Ok(())}
            apply(c, id, source, &first)?;
            for seq in seqs(c,"SELECT seq FROM hosted_room_events WHERE room_id=? AND seq>? AND seq<=? AND kind IN ('turn.settled','turn.cancelled','turn.failed','turn.deferred','room.continued','room.assignment','room.routed','message.member') AND json_extract(payload_json,'$.discussion_event_id')=?",params![id,source,n,discussion])?{
                c.execute("INSERT OR REPLACE INTO hosted_room_policy_events VALUES(?,?,?,?,?)",params![id,original,discussion,seq,event(c,id,seq)?.to_string()]).map_err(sql)?;
            }
            return Ok(());
        }
        "message.user" => {
            if thread.is_empty() || discussion.is_empty() {
                return Ok(());
            }
            c.execute(
                "INSERT OR REPLACE INTO hosted_room_policy_threads VALUES(?,?,?,?,0)",
                params![id, thread, discussion, n],
            )
            .map_err(sql)?;
            transcript(c, id, thread, n, k, None)?;
        }
        "turn.settled" | "turn.cancelled" | "turn.failed" | "turn.deferred" => {
            let task = field(p, "task_id");
            let generation = if k == "turn.deferred" {
                p["execution_generation"].as_i64().unwrap_or(0)
            } else {
                0
            };
            if !task.is_empty() {
                c.execute(
                    "INSERT OR IGNORE INTO hosted_room_policy_publications VALUES(?,?,?,?,?)",
                    params![id, task, k, generation, n],
                )
                .map_err(sql)?;
            }
            let mut seen = seen_through(k, p);
            if k == "turn.settled" && !field(p, "message_event_id").is_empty() {
                if let Some(seq)=c.query_row("SELECT seq FROM hosted_room_events WHERE room_id=? AND kind='message.member' AND event_id=? AND json_extract(payload_json,'$.discussion_event_id')=?",params![id,field(p,"message_event_id"),discussion],|r|r.get::<_,i64>(0)).optional().map_err(sql)?{
                    seen=seen.max(seq);
                    transcript(c,id,thread,seq,"message.member",Some(n))?;
                }
            } else {
                transcript(c, id, thread, n, k, None)?;
            }
            let member = field(p, "member_id");
            if !member.is_empty() && seen > 0 {
                c.execute("INSERT INTO hosted_room_policy_watermarks VALUES(?,?,?,?) ON CONFLICT(room_id,thread_id,member_id) DO UPDATE SET seen_through_seq=max(seen_through_seq,excluded.seen_through_seq)",params![id,thread,member,seen]).map_err(sql)?;
            }
        }
        "message.member" | "room.assignment" | "room.routed" => {}
        _ => return Ok(()),
    }
    c.execute("INSERT OR REPLACE INTO hosted_room_policy_events SELECT ?1,?2,?3,?4,?5 WHERE ?6='message.user' OR EXISTS(SELECT 1 FROM hosted_room_policy_events WHERE room_id=?1 AND discussion_event_id=?3)",params![id,thread,discussion,n,v.to_string(),k]).map_err(sql)?;
    Ok(())
}
fn discussion(
    c: &Connection,
    id: &str,
    thread: &str,
    d: &str,
    cap: i64,
) -> RoomResult<BTreeSet<i64>> {
    let mut selected = BTreeSet::new();
    for (receipt, bound) in [(false, cap), (true, MAX_ACTIVE_RETRY_RECEIPTS)] {
        let active=seqs(c,"SELECT seq FROM hosted_room_policy_events WHERE room_id=? AND discussion_event_id=? AND (json_extract(event_json,'$.kind')='turn.deferred')=? ORDER BY seq LIMIT ?",params![id,d,receipt,bound.saturating_add(1)])?;
        if active.len() as i64 > bound {
            return Err(fail());
        }
        selected.extend(active);
    }
    let bound = MAX_THREAD_TRANSCRIPT_EVENTS
        .saturating_mul(cap.saturating_add(MAX_ACTIVE_RETRY_RECEIPTS + 2));
    let history=seqs(c,"SELECT seq FROM hosted_room_policy_transcript WHERE room_id=?1 AND thread_id=?2 UNION SELECT settled_seq FROM hosted_room_policy_transcript WHERE room_id=?1 AND thread_id=?2 AND settled_seq IS NOT NULL LIMIT ?3",params![id,thread,bound.saturating_add(1)])?;
    if history.len() as i64 > bound {
        return Err(fail());
    }
    selected.extend(history);
    for n in selected.clone() {
        let v = event(c, id, n)?;
        if v["kind"] == "turn.settled" && v["payload"]["passed"] != true {
            selected.extend(seqs(c,"SELECT seq FROM hosted_room_events WHERE room_id=? AND event_id=? AND kind='message.user' AND json_extract(payload_json,'$.thread_id')=?",params![id,field(&v["payload"],"discussion_event_id"),thread])?);
        }
    }
    Ok(selected)
}
fn collect(c: &Connection, id: &str, chosen: BTreeSet<i64>) -> RoomResult<Vec<Object>> {
    chosen.into_iter().map(|n|{
        let mut v=event(c,id,n)?;
        if let Some(raw)=c.query_row("SELECT payload_json FROM hosted_room_events WHERE room_id=? AND kind='room.members_changed' AND seq>? ORDER BY seq LIMIT 1",params![id,n],|r|r.get::<_,String>(0)).optional().map_err(sql)?{
            v["_historical_members"]=serde_json::from_str::<Value>(&raw).map_err(invalid)?["previous_members"].clone();
        }
        v.as_object().cloned().ok_or_else(fail)
    }).collect()
}

pub type SQLiteHostedRoomPolicyRepository = HostedStore;
impl HostedRoomPolicyRepository for HostedStore {
    fn snapshot(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        latest_seq: i64,
        max_active_events: i64,
    ) -> RoomResult<PolicySnapshot> {
        self.with(placement,true,|c|{
            let id=room_id;
            let cap=init(c,max_active_events)?;
            let last:i64=c.query_row("SELECT next_seq-1 FROM hosted_rooms WHERE room_id=? AND disbanded_at IS NULL",[id],|r|r.get(0)).optional().map_err(sql)?.ok_or_else(fail)?;
            c.execute("INSERT OR IGNORE INTO hosted_room_policy_cursors(room_id) VALUES(?)",[id]).map_err(sql)?;
            let mut cursor:i64=c.query_row("SELECT through_seq FROM hosted_room_policy_cursors WHERE room_id=?",[id],|r|r.get(0)).map_err(sql)?;
            if cursor>last||latest_seq>last{return Err(fail())}
            while cursor<latest_seq{
                cursor+=1;
                let v=event(c,id,cursor)?;
                apply(c,id,cursor,&v)?;
                fenced_update(c,"UPDATE hosted_room_policy_cursors SET through_seq=?,updated_at=? WHERE room_id=? AND through_seq=?",params![cursor,v["created_at"].as_f64().unwrap_or(0.0),id,cursor-1],fail())?;
            }
            let stopped:i64=c.query_row("SELECT stopped_through_seq FROM hosted_room_policy_cursors WHERE room_id=?",[id],|r|r.get(0)).map_err(sql)?;
            let mut snapshot=PolicySnapshot{through_seq:cursor,stopped_through_seq:stopped,events:vec![],watermarks:BTreeMap::new()};
            if let Some((thread,d))=c.query_row("SELECT thread_id,discussion_event_id FROM hosted_room_policy_threads WHERE room_id=? AND completed=0 AND latest_user_seq>? ORDER BY latest_user_seq,thread_id LIMIT 1",params![id,stopped],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional().map_err(sql)?{
                snapshot.events=collect(c,id,discussion(c,id,&thread,&d,cap)?)?;
                let mut s=c.prepare("SELECT member_id,seen_through_seq FROM hosted_room_policy_watermarks WHERE room_id=? AND thread_id=?").map_err(sql)?;
                let mut rows=s.query(params![id,thread]).map_err(sql)?;
                while let Some(r)=rows.next().map_err(sql)?{snapshot.watermarks.insert((thread.clone(),r.get(0).map_err(sql)?),r.get(1).map_err(sql)?);}
            }
            Ok(snapshot)
        })
    }

    fn compact_completed(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        max_active_events: i64,
    ) -> RoomResult<()> {
        self.with(placement,true,|c|{
            init(c,max_active_events)?;
            c.execute("DELETE FROM hosted_room_policy_events WHERE room_id=?1 AND discussion_event_id IN (SELECT discussion_event_id FROM hosted_room_policy_threads WHERE room_id=?1 AND completed=1)",[room_id]).map_err(sql)?;
            c.execute("DELETE FROM hosted_room_policy_threads WHERE room_id=? AND completed=1",[room_id]).map_err(sql)?;
            Ok(())
        })
    }

    fn publication_exists(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        task_id: &str,
        status: &str,
        execution_generation: i64,
        max_active_events: i64,
    ) -> RoomResult<bool> {
        self.with(placement,true,|c|{
            init(c,max_active_events)?;
            c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_policy_publications WHERE room_id=?1 AND task_id=?2 AND ((?3='deferred' AND kind='turn.deferred' AND execution_generation=?4) OR (?3!='deferred' AND kind IN ('turn.settled','turn.failed','turn.cancelled'))))",params![room_id,task_id,status,execution_generation],|r|r.get(0)).map_err(sql)
        })
    }

    fn events_for_task(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        source_event_seq: i64,
        input_context: Option<&Object>,
        task_id: Option<&str>,
        max_active_events: i64,
    ) -> RoomResult<Vec<Object>> {
        self.with(placement,true,|c|{
            let cap=init(c,max_active_events)?;
            let id=room_id;
            let mut selected=BTreeSet::new();
            if let Some(task)=task_id.filter(|v|!v.is_empty()){
                let digest=task.strip_prefix("dtask:").unwrap_or(task);
                for n in seqs(c,"SELECT seq FROM hosted_room_events WHERE room_id=? AND event_id IN (?,?)",params![id,format!("dmessage:{digest}"),format!("dterminal:{digest}")])?{
                    if event(c,id,n)?["payload"]["task_id"]!=task{return Err(fail())}
                    selected.insert(n);
                }
            }
            let exists=c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_events WHERE room_id=? AND seq=? AND kind='message.user')",params![id,source_event_seq],|r|r.get::<_,bool>(0)).map_err(sql)?;
            if !exists{return if input_context.is_some(){Err(fail())}else{collect(c,id,selected)}}
            let source=event(c,id,source_event_seq)?;
            let thread=field(&source["payload"],"thread_id");
            selected.insert(source_event_seq);
            if let Some(input)=input_context{
                let context=validate_task_input(&json!(input)).map_err(invalid)?;
                if thread.is_empty(){return Err(fail())}
                for seq in context["event_seqs"].as_array().ok_or_else(fail)?{selected.insert(seq.as_i64().ok_or_else(fail)?);}
                selected.extend(seqs(c,"SELECT seq FROM hosted_room_events WHERE room_id=? AND kind='message.user' AND json_extract(payload_json,'$.thread_id')=? AND seq>=? ORDER BY seq DESC LIMIT ?",params![id,thread,source_event_seq,cap])?);
            }else{
                selected.extend(discussion(c,id,thread,field(&source,"event_id"),cap)?);
            }
            collect(c,id,selected)
        })
    }
}
