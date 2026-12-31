use super::{
    _hosted_rooms_common::{epoch as check_epoch, *},
    _hosted_rooms_legacy_import::copy_rows,
    _hosted_store::HostedStore,
};
use crate::{
    persistence::{authority::vocabulary::OwnerRule, gateway::hosted_rooms::*},
    session_rules::hosted_rooms as rules,
};
use rusqlite::{params, Connection, OptionalExtension, Params};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use HostedPlacement::{Profile, Shared};
use RoomErrorKind::{
    AuthorityConflictError, AuthoritySupersededError, EventConflictError, EventCursorConflictError,
    HostedRoomRefusal, RoomConflictError, RoomMembershipBusyError, RoomMembershipConflictError,
    RoomNotFoundError,
};

pub type SQLiteHostedRoomRepository = HostedStore;
const OWNER: &str = "gateway.hosted.owner.v1:";
const TRANSPORT: &str = "gateway.hosted.transport.v1:";
fn home_key(v: Value) -> String {
    format!(
        "gateway.hosted.member_homes.v1:{}",
        rules::compact_json(&v, true)
    )
}
fn time(v: Option<f64>) -> f64 {
    v.unwrap_or_else(crate::cron::jobs_time::now_epoch)
}
fn obj(v: Value) -> RoomResult<Object> {
    v.as_object()
        .cloned()
        .ok_or_else(|| invalid("expected object"))
}
fn list(c: &Connection, q: &str, args: impl Params) -> RoomResult<Vec<String>> {
    let mut s = c.prepare(q).map_err(sql)?;
    let rows = s.query_map(args, |r| r.get(0)).map_err(sql)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql)
}
fn meta(c: &Connection, key: &str) -> RoomResult<Option<String>> {
    c.query_row("SELECT value FROM state_meta WHERE key=?", [key], |r| {
        r.get(0)
    })
    .optional()
    .map_err(sql)
}
fn deny() -> HostedRoomError {
    error(HostedRoomRefusal, "permission_denied")
}
fn claim(
    c: &Connection,
    e: i64,
    id: &str,
    actor: &str,
    rule: Option<&OwnerRule>,
    create: bool,
) -> RoomResult<()> {
    check_epoch(c, e)?;
    ident(id)?;
    if actor.trim().is_empty() {
        return Err(deny());
    }
    let key = format!("{OWNER}{id}");
    if let Some(old)=meta(c,&key)? {
        let rule=rule.map(|r|crate::session_rules::legacy_local::OwnerRule{host_subject:r.host_subject.clone(),login_providers:r.login_providers.clone(),messaging_labels:r.messaging_labels.clone()});
        if crate::session_rules::legacy_local::same_owner(&old,actor,rule.as_ref()){return Ok(())}
    } else if create && c.execute("INSERT INTO state_meta(key,value) SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM hosted_rooms WHERE room_id=?3 UNION ALL SELECT 1 FROM hosted_room_retired_ids WHERE room_id=?3)",params![key,actor,id]).map_err(sql)?==1{return Ok(())}
    Err(deny())
}
fn ident(id: &str) -> RoomResult<String> {
    rules::identifier(&json!(id), "identifier", 128).map_err(invalid)
}
fn name_of(s: &str) -> RoomResult<&str> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > rules::MAX_ROOM_NAME_CHARS {
        return Err(invalid("invalid room name"));
    }
    Ok(s)
}
fn room(c: &Connection, id: &str, all: bool) -> RoomResult<Value> {
    let mut v=c.query_row("SELECT * FROM hosted_rooms WHERE room_id=? AND (? OR disbanded_at IS NULL)",params![id,all],|r|{
        Ok(json!({"room_id":id,"name":r.get::<_,String>("name")?,"members":r.get::<_,String>("members_json")?,
        "authority_gateway_id":r.get::<_,String>("authority_gateway_id")?,"authority_epoch":r.get::<_,i64>("authority_epoch")?,
        "revision":r.get::<_,i64>("revision")?,"created_at":r.get::<_,f64>("created_at")?,"updated_at":r.get::<_,f64>("updated_at")?,
        "latest_seq":r.get::<_,i64>("next_seq")?-1,"disbanded_at":r.get::<_,Option<f64>>("disbanded_at")?,"idempotent":false}))
    }).optional().map_err(sql)?.ok_or_else(||error(RoomNotFoundError,"hosted room not found"))?;
    v["members"] = serde_json::from_str(v["members"].as_str().unwrap_or("")).map_err(invalid)?;
    if v["disbanded_at"].is_null() {
        v.as_object_mut().unwrap().remove("disbanded_at");
    }
    Ok(v)
}
fn event(c: &Connection, id: &str, eid: &str) -> RoomResult<Option<Value>> {
    let Some(mut v)=c.query_row("SELECT * FROM hosted_room_events WHERE room_id=? AND event_id=?",params![id,eid],|r|{
        Ok(json!({"room_id":id,"seq":r.get::<_,i64>("seq")?,"event_id":eid,"kind":r.get::<_,String>("kind")?,
        "actor":r.get::<_,String>("actor_json")?,"authority_epoch":r.get::<_,Option<i64>>("authority_epoch")?,
        "payload":r.get::<_,String>("payload_json")?,"created_at":r.get::<_,f64>("created_at")?,"idempotent":false}))
    }).optional().map_err(sql)? else{return Ok(None)};
    for k in ["actor", "payload"] {
        v[k] = serde_json::from_str(v[k].as_str().unwrap_or("")).map_err(invalid)?;
    }
    Ok(Some(v))
}
fn latest(c: &Connection, id: &str, kind: &str, before: Option<i64>) -> RoomResult<Option<Value>> {
    let raw:Option<String>=c.query_row("SELECT payload_json FROM hosted_room_events WHERE room_id=?1 AND kind=?2 AND (?3 IS NULL OR seq<?3) ORDER BY seq DESC LIMIT 1",params![id,kind,before],|r|r.get(0)).optional().map_err(sql)?;
    raw.map(|s| serde_json::from_str(&s).map_err(invalid))
        .transpose()
}
fn authority(r: &Value, g: &str, e: i64) -> RoomResult<()> {
    if r["authority_gateway_id"] != g || r["authority_epoch"] != e {
        return Err(error(AuthorityConflictError, "stale hosted room authority"));
    }
    Ok(())
}
fn system(id: &str) -> Value {
    json!({"kind":"system","id":id})
}
#[allow(clippy::too_many_arguments)]
fn append(
    c: &Connection,
    id: &str,
    eid: &str,
    kind: &str,
    actor: Value,
    payload: Value,
    g: &str,
    e: i64,
    cursor: Option<i64>,
    reserve: bool,
    now: f64,
) -> RoomResult<Value> {
    ident(eid)?;
    let target = if kind == "authority.claimed" {
        e.checked_add(1).ok_or_else(|| invalid("epoch exhausted"))?
    } else {
        e
    };
    if let Some(mut old) = event(c, id, eid)? {
        if old["kind"] != kind
            || old["actor"] != actor
            || old["payload"] != payload
            || old["authority_epoch"] != target
        {
            return Err(error(EventConflictError, "event_id conflict"));
        }
        old["idempotent"] = json!(true);
        return Ok(old);
    }
    let r = room(c, id, false)?;
    authority(&r, g, e)?;
    let last = r["latest_seq"].as_i64().unwrap();
    if cursor.is_some_and(|s| s != last) {
        return Err(error(
            EventCursorConflictError,
            "room changed before publication",
        ));
    }
    if matches!(kind, "message.member" | "message.user") {
        if let Some(manifest) = payload.get("attachments") {
            super::hosted_room_attachments::retain_message_attachments(c, id, eid, manifest, now)?;
        }
    }
    let a = actor.to_string();
    let p = rules::canonical_json(&payload, "payload", rules::MAX_EVENT_JSON_BYTES, false)
        .map_err(invalid)?;
    let n = (eid.len() + kind.len() + a.len() + p.len()) as i64;
    let control =
        rules::CONTROL_EVENT_KINDS.contains(&kind) || (reserve && actor["kind"] == "gateway");
    let extra = if control {
        rules::CONTROL_EVENT_BYTE_RESERVE
    } else {
        0
    };
    let (used,total):(i64,i64)=c.query_row("SELECT event_bytes,(SELECT sum(event_bytes) FROM hosted_rooms) FROM hosted_rooms WHERE room_id=?",[id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(sql)?;
    if last
        >= (rules::MAX_EVENTS_PER_ROOM
            + if control {
                rules::CONTROL_EVENT_COUNT_RESERVE
            } else {
                0
            }) as i64
        || used.saturating_add(n) > (rules::MAX_ROOM_EVENT_BYTES + extra) as i64
        || total.saturating_add(n) > (rules::MAX_GATEWAY_EVENT_BYTES + extra) as i64
    {
        return Err(invalid("history capacity exceeded"));
    }
    c.execute("INSERT INTO hosted_room_events(room_id,seq,event_id,kind,actor_json,authority_epoch,payload_json,created_at) VALUES(?,?,?,?,?,?,?,?)",params![id,last+1,eid,kind,a,target,p,now]).map_err(sql)?;
    fenced_update(c,"UPDATE hosted_rooms SET next_seq=next_seq+1,event_bytes=event_bytes+?,updated_at=? WHERE room_id=? AND next_seq=? AND authority_gateway_id=? AND authority_epoch=?",params![n,now,id,last+1,g,e],error(AuthorityConflictError,"sequence fence lost"))?;
    event(c, id, eid)?.ok_or_else(|| invalid("event missing"))
}
fn transfer(
    c: &Connection,
    id: &str,
    eid: &str,
    old: &str,
    e: i64,
    new: &str,
    t: f64,
) -> RoomResult<Object> {
    ident(new)?;
    let target = e
        .checked_add(1)
        .ok_or_else(|| invalid("authority epoch exhausted"))?;
    let ev = append(
        c,
        id,
        eid,
        "authority.claimed",
        system("authority-control"),
        json!({"previous_gateway_id":old,"authority_gateway_id":new,"authority_epoch":target}),
        old,
        e,
        None,
        true,
        t,
    )?;
    if ev["idempotent"] == false {
        fenced_update(c,"UPDATE hosted_rooms SET authority_gateway_id=?,authority_epoch=?,revision=revision+1 WHERE room_id=? AND authority_gateway_id=? AND authority_epoch=?",params![new,target,id,old,e],error(AuthorityConflictError,"authority changed"))?;
    }
    let mut r = room(c, id, false)?;
    authority(&r, new, target)
        .map_err(|_| error(AuthoritySupersededError, "authority superseded"))?;
    r["idempotent"] = ev["idempotent"].clone();
    r["claim_event"] = ev;
    obj(r)
}

impl HostedRoomRepository for HostedStore {
    fn claim_owner(
        &self,
        epoch: i64,
        room_id: &str,
        actor: &str,
        owner: Option<&OwnerRule>,
    ) -> RoomResult<()> {
        self.with(Profile, false, |c| {
            claim(c, epoch, room_id, actor, owner, false)
        })
    }

    fn create_room(&self, request: CreateRoomRequest<'_>) -> RoomResult<Object> {
        let q = request;
        let id = ident(q.room_id)?;
        let g = ident(q.authority_gateway_id)?;
        let name = name_of(q.name)?;
        let members = json!(q.members);
        let (_, encoded) = rules::validate_members(&members).map_err(invalid)?;
        let t = time(q.now);
        self.with(q.placement,true,|c|{
            if let Some(o)=q.owner{
                if q.placement!=Profile{return Err(deny())}
                claim(c,o.epoch,&id,&o.actor,o.rule.as_ref(),true)?;
            }
            if c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_retired_ids WHERE room_id=?)",[&id],|r|r.get::<_,bool>(0)).map_err(sql)? {return Err(error(RoomConflictError,"room retired"))}
            if c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_rooms WHERE room_id=?)",[&id],|r|r.get::<_,bool>(0)).map_err(sql)?{
                let mut r=room(c,&id,false)?;
                if r["name"]!=name || r["members"]!=members || r["authority_gateway_id"]!=g{return Err(error(RoomConflictError,"different room exists"))}
                r["idempotent"]=json!(true);
                return obj(r)
            }
            fenced_update(c,"INSERT INTO hosted_rooms(room_id,name,members_json,authority_gateway_id,created_at,updated_at) SELECT ?1,?2,?3,?4,?5,?5 WHERE (SELECT count(*) FROM hosted_rooms WHERE disbanded_at IS NULL)<?6",params![id,name,encoded,g,t,rules::MAX_ACTIVE_ROOMS as i64],invalid("room capacity exceeded"))?;
            obj(room(c,&id,false)?)
        })
    }

    fn bind_transport(&self, epoch: i64, session_id: &str, binding: &str) -> RoomResult<()> {
        self.with(Profile, true, |c| {
            check_epoch(c, epoch)?;
            let key = format!("{TRANSPORT}{session_id}");
            if let Some(existing) = meta(c, &key)? {
                if existing != binding {
                    return Err(deny());
                }
            } else {
                c.execute(
                    "INSERT INTO state_meta(key,value) VALUES(?,?)",
                    params![key, binding],
                )
                .map_err(sql)?;
            }
            Ok(())
        })
    }

    fn label_room_session(&self, epoch: i64, session_id: &str, title: &str) -> RoomResult<()> {
        self.with(Profile, true, |c| {
            check_epoch(c, epoch)?;
            c.execute(
                "UPDATE sessions SET title=?,hidden=1 WHERE id=?",
                params![title, session_id],
            )
            .map_err(sql)?;
            Ok(())
        })
    }

    fn ensure_room_member_session(&self, session_id: &str, title: &str) -> RoomResult<String> {
        self.with(Profile,true,|c|{
            let title=super::super::conversation::_store::titles::sanitize_title(Some(title)).map_err(sql)?.ok_or_else(||invalid("missing title"))?;
            c.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,title,hidden,started_at) SELECT ?1,0,'active',0,'[]','bot_room',?2,1,?3 WHERE NOT EXISTS(SELECT 1 FROM sessions WHERE id=?1 OR title=?2)",params![session_id,title,time(None)]).map_err(sql)?;
            if !c.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND title=? AND source='bot_room')",params![session_id,title],|r|r.get::<_,bool>(0)).map_err(sql)? {return Err(error(HostedRoomRefusal,"room session conflict"))}
            Ok(session_id.into())
        })
    }

    fn rename_room(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        event_id: &str,
        name: &str,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        self.with(placement, true, |c| {
            let name = name_of(name)?;
            let r = room(c, room_id, false)?;
            let ev = append(
                c,
                room_id,
                event_id,
                "room.renamed",
                system("room-control"),
                json!({"name":name}),
                r["authority_gateway_id"].as_str().unwrap(),
                r["authority_epoch"].as_i64().unwrap(),
                None,
                false,
                time(now),
            )?;
            if ev["idempotent"] == false {
                c.execute(
                    "UPDATE hosted_rooms SET name=?,revision=revision+1 WHERE room_id=?",
                    params![name, room_id],
                )
                .map_err(sql)?;
            }
            let mut r = room(c, room_id, false)?;
            r["idempotent"] = ev["idempotent"].clone();
            r["event"] = ev;
            obj(r)
        })
    }

    fn replace_members(&self, request: ReplaceMembersRequest<'_>) -> RoomResult<Object> {
        let q = request;
        let id = q.room_id;
        let members = json!(q.members);
        let (next, encoded) = rules::validate_members(&members).map_err(invalid)?;
        self.with(q.placement,true,|c|{
            let mut r=room(c,id,false)?;
            authority(&r,q.authority_gateway_id,q.authority_epoch)?;
            if let Some(ev)=event(c,id,q.event_id)?{
                if ev["kind"]!="room.members_changed"||ev["payload"]["members"]!=members||ev["payload"]["expected_revision"]!=q.expected_revision{return Err(error(EventConflictError,"different membership edit"))}
                r["idempotent"]=json!(true);
                return obj(r)
            }
            if r["revision"]!=q.expected_revision||r["latest_seq"]!=q.expected_latest_seq{return Err(error(RoomMembershipConflictError,"room changed"))}
            if r["members"]==members{return obj(r)}
            if !q.ready{return Err(error(RoomMembershipBusyError,"room busy"))}
            let mut former=Vec::new();
            for raw in list(c,"SELECT payload_json FROM hosted_room_events WHERE room_id=? AND kind='room.members_changed' ORDER BY seq DESC",[id])? {
                let v:Value=serde_json::from_str(&raw).map_err(invalid)?;
                former.push(v["previous_members"].as_array().ok_or_else(||invalid("invalid roster history"))?.clone());
            }
            let context=rules::context_from_payload(&latest(c,id,rules::CONTEXT_EVENT_KIND,None)?.unwrap_or_default());
            rules::check_member_edit(next,r["members"].as_array().ok_or_else(||invalid("invalid roster"))?,&former,&context).map_err(invalid)?;
            append(c,id,q.event_id,"room.members_changed",system("room-control"),json!({"members":members,"previous_members":r["members"],"expected_revision":q.expected_revision}),q.authority_gateway_id,q.authority_epoch,Some(q.expected_latest_seq),false,time(None))?;
            c.execute("UPDATE hosted_rooms SET revision=revision+1,members_json=? WHERE room_id=?",params![encoded,id]).map_err(sql)?;
            obj(room(c,id,false)?)
        })
    }

    fn append_event(&self, request: AppendEventRequest<'_>) -> RoomResult<Object> {
        let q = request;
        let (actor, _) = rules::validate_actor(&json!(q.actor), q.kind).map_err(invalid)?;
        if actor["kind"] == "system"
            || (actor["kind"] == "gateway" && actor["id"] != q.authority_gateway_id)
        {
            return Err(deny());
        }
        self.with(q.placement, true, |c| {
            obj(append(
                c,
                q.room_id,
                q.event_id,
                q.kind,
                actor,
                json!(q.payload),
                q.authority_gateway_id,
                q.authority_epoch,
                q.expected_latest_seq,
                q.control_reserve,
                time(q.now),
            )?)
        })
    }

    fn save_room_settings(&self, request: SaveRoomSettingsRequest<'_>) -> RoomResult<Object> {
        let q = request;
        self.with(q.placement, true, |c| {
            let old = event(c, q.room_id, q.event_id)?
                .filter(|ev| ev["kind"] == rules::CONTEXT_EVENT_KIND)
                .map(|v| v["payload"].clone());
            let current = rules::context_from_payload(
                &old.clone()
                    .or(latest(c, q.room_id, rules::CONTEXT_EVENT_KIND, None)?)
                    .unwrap_or_default(),
            );
            let context = rules::validate_context(
                q.purpose,
                q.notes,
                q.routing.unwrap_or(current["routing"].as_str().unwrap()),
                q.lead_member_id
                    .unwrap_or(current["lead_member_id"].as_str().unwrap()),
            )
            .map_err(invalid)?;
            if old.is_none() && context["routing"] == "lead" {
                let r = room(c, q.room_id, false)?;
                if !q
                    .seated_member_ids
                    .iter()
                    .any(|s| context["lead_member_id"] == s.as_str())
                    || !r["members"].as_array().is_some_and(|ms| {
                        ms.iter()
                            .any(|m| m["member_id"] == context["lead_member_id"])
                    })
                {
                    return Err(invalid("lead must be seated"));
                }
            }
            let payload = old
                .map(|o| rules::retry_fields(&context, &o))
                .unwrap_or_else(|| context.clone());
            let ev = append(
                c,
                q.room_id,
                q.event_id,
                rules::CONTEXT_EVENT_KIND,
                system("room-control"),
                payload,
                q.authority_gateway_id,
                q.authority_epoch,
                None,
                false,
                time(q.now),
            )?;
            obj(json!({"context":context,"event":ev}))
        })
    }

    fn disband_room(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        expected_gateway_id: &str,
        expected_epoch: i64,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        self.with(placement,true,|c|{
            let t=time(now);
            let eid="system:room-disbanded";
            if let Some(retired)=c.query_row("SELECT retired_at FROM hosted_room_retired_ids WHERE room_id=?",[room_id],|r|r.get::<_,f64>(0)).optional().map_err(sql)?{
                let mut replay=json!({"room_id":room_id,"disbanded_at":retired,"idempotent":true});
                if let Some(mut ev)=event(c,room_id,eid)?{ev["idempotent"]=json!(true);replay["event"]=ev;}else{replay["history_expired"]=json!(true)}
                return obj(replay)
            }
            authority(&room(c,room_id,false)?,expected_gateway_id,expected_epoch)?;
            if c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_owed_revokes WHERE room_id=? AND held=1 AND expires_at>?)",params![room_id,t],|r|r.get::<_,bool>(0)).map_err(sql)? {return Err(error(RoomErrorKind::RoomHeldGrantsPendingError,"outstanding grants"))}
            c.execute("DELETE FROM hosted_room_owed_revokes WHERE room_id=? AND held=1 AND expires_at<=?",params![room_id,t]).map_err(sql)?;
            let ev=append(c,room_id,eid,"room.disbanded",system("room-control"),json!({"room_id":room_id}),expected_gateway_id,expected_epoch,None,true,t)?;
            fenced_update(c,"UPDATE hosted_rooms SET disbanded_at=?,revision=revision+1 WHERE room_id=? AND disbanded_at IS NULL",params![t,room_id],error(RoomConflictError,"room already retired"))?;
            c.execute("INSERT INTO hosted_room_retired_ids VALUES(?,?)",params![room_id,t]).map_err(sql)?;
            if table_exists(c,"state_meta")?{
                let prefix=format!("{},",home_key(json!([room_id])).trim_end_matches(']'));
                c.execute("DELETE FROM state_meta WHERE substr(key,1,length(?1))=?1",[prefix]).map_err(sql)?;
            }
            obj(json!({"room_id":room_id,"disbanded_at":t,"idempotent":false,"event":ev}))
        })
    }

    fn claim_authority(&self, request: ClaimAuthorityRequest<'_>) -> RoomResult<Object> {
        let q = request;
        self.with(q.placement, true, |c| {
            transfer(
                c,
                q.room_id,
                q.event_id,
                q.expected_gateway_id,
                q.expected_epoch,
                q.new_gateway_id,
                time(q.now),
            )
        })
    }

    fn claim_router_call(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        discussion_event_id: &str,
        owner: &str,
        expires_at: f64,
        now: Option<f64>,
    ) -> RoomResult<bool> {
        self.with(placement,true,|c|Ok(c.execute("INSERT INTO hosted_room_router_claims(room_id,discussion_event_id,owner,expires_at) VALUES(?,?,?,?) ON CONFLICT(room_id,discussion_event_id) DO UPDATE SET owner=excluded.owner,expires_at=excluded.expires_at WHERE expires_at<=?",params![room_id,discussion_event_id,owner,expires_at,time(now)]).map_err(sql)?==1))
    }

    fn release_router_call(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        discussion_event_id: &str,
        owner: &str,
    ) -> RoomResult<()> {
        self.with(placement,true,|c|{
            c.execute("DELETE FROM hosted_room_router_claims WHERE room_id=? AND discussion_event_id=? AND owner=?",params![room_id,discussion_event_id,owner]).map_err(sql)?;
            Ok(())
        })
    }

    fn record_member_home(&self, room_id: &str, member_id: &str, home: &str) -> RoomResult<()> {
        self.with(Profile, true, |c| {
            let k = home_key(json!([room_id, member_id]));
            let mut homes: Vec<String> =
                serde_json::from_str(&meta(c, &k)?.unwrap_or_else(|| "[]".into()))
                    .map_err(invalid)?;
            if !homes.iter().any(|s| s == home) {
                homes.push(home.into());
                c.execute(
                    "INSERT OR REPLACE INTO state_meta(key,value) VALUES(?,?)",
                    params![k, json!(homes).to_string()],
                )
                .map_err(sql)?;
            }
            Ok(())
        })
    }

    fn member_homes(&self, room_id: &str, member_id: &str) -> RoomResult<Vec<String>> {
        self.with(Profile, false, |c| {
            serde_json::from_str(
                &meta(c, &home_key(json!([room_id, member_id])))?.unwrap_or_else(|| "[]".into()),
            )
            .map_err(invalid)
        })
    }

    fn record_attempt_home(
        &self,
        room_id: &str,
        member_id: &str,
        task_id: &str,
        generation: i64,
        home: &str,
    ) -> RoomResult<()> {
        self.with(Profile, true, |c| {
            c.execute(
                "INSERT OR IGNORE INTO state_meta(key,value) VALUES(?,?)",
                params![
                    home_key(json!([room_id, member_id, task_id, generation])),
                    home
                ],
            )
            .map_err(sql)?;
            Ok(())
        })
    }

    fn attempt_home(
        &self,
        room_id: &str,
        member_id: &str,
        task_id: &str,
        generation: i64,
    ) -> RoomResult<Option<String>> {
        self.with(Profile, false, |c| {
            meta(
                c,
                &home_key(json!([room_id, member_id, task_id, generation])),
            )
        })
    }

    fn stopping_attempt_homes(&self, room_id: &str, member_id: &str) -> RoomResult<Vec<String>> {
        self.with(Profile,false,|c|{
            let mut homes=BTreeSet::new();
            if table_exists(c,"hosted_room_driver_tasks")?{
                let mut s=c.prepare("SELECT task_id,execution_generation FROM hosted_room_driver_tasks WHERE room_id=? AND status IN ('stopping','deferred')").map_err(sql)?;
                let mut rows=s.query([room_id]).map_err(sql)?;
                while let Some(r)=rows.next().map_err(sql)?{
                    let key=home_key(json!([room_id,member_id,r.get::<_,String>(0).map_err(sql)?,r.get::<_,i64>(1).map_err(sql)?]));
                    if let Some(h)=meta(c,&key)? {homes.insert(h);}
                }
            }
            Ok(homes.into_iter().collect())
        })
    }

    fn prune_disbanded_rooms(
        &self,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<i64> {
        self.with(placement,true,|c|{
            let cutoff=time(now)-rules::DISBANDED_ROOM_RETENTION_SECONDS as f64;
            let mut count=0;
            for id in list(c,"SELECT room_id FROM hosted_rooms WHERE disbanded_at<? OR room_id IN (SELECT room_id FROM hosted_rooms WHERE disbanded_at IS NOT NULL ORDER BY disbanded_at DESC,room_id LIMIT -1 OFFSET ?)",params![cutoff,rules::MAX_DISBANDED_ROOM_TOMBSTONES as i64])? {
                let mut busy=false;
                for table in ["hosted_room_owed_revokes","hosted_room_links","hosted_room_driver_tasks","hosted_room_attachments","hosted_room_remote_runs","hosted_room_peer_reservations"]{
                    if table_exists(c,table)? && c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE room_id=?)"),[&id],|r|r.get::<_,bool>(0)).map_err(sql)? {busy=true;break}
                }
                if busy{continue}
                c.execute("DELETE FROM hosted_room_events WHERE room_id=?",[&id]).map_err(sql)?;
                c.execute("DELETE FROM hosted_room_router_claims WHERE room_id=?",[&id]).map_err(sql)?;
                fenced_update(c,"DELETE FROM hosted_rooms WHERE room_id=? AND disbanded_at IS NOT NULL",[&id],invalid("lost retirement fence"))?;
                count+=1;
            }
            Ok(count)
        })
    }

    fn owner(&self, room_id: &str) -> RoomResult<Option<String>> {
        self.with(Profile, false, |c| meta(c, &format!("{OWNER}{room_id}")))
    }

    fn owned_rooms(&self) -> RoomResult<BTreeSet<String>> {
        self.with(Profile, false, |c| {
            Ok(list(
                c,
                "SELECT substr(key,length(?1)+1) FROM state_meta WHERE substr(key,1,length(?1))=?1",
                [OWNER],
            )?
            .into_iter()
            .collect())
        })
    }

    fn probe_room_owner(&self, room_id: &str) -> RoomResult<bool> {
        if !self.profile.try_exists().map_err(invalid)? {
            return Ok(false);
        }
        self.with(Profile, false, |c| {
            Ok(table_exists(c, "state_meta")? && meta(c, &format!("{OWNER}{room_id}"))?.is_some())
        })
    }

    fn transport_binding(&self, session_id: &str) -> RoomResult<Option<String>> {
        self.with(Profile, false, |c| {
            meta(c, &format!("{TRANSPORT}{session_id}"))
        })
    }

    fn member_authorized(
        &self,
        guard: &HostedMemberGuard,
        epoch: i64,
        operation: &str,
    ) -> RoomResult<bool> {
        self.with(Profile,false,|c|{
            check_epoch(c,epoch)?;
            if !guard.home_current || meta(c,&format!("{OWNER}{}",guard.room_id))?.as_ref()!=Some(&guard.owner){return Ok(false)}
            let r=match room(c,&guard.room_id,false){Ok(r)=>r,Err(HostedRoomError::Room{kind:RoomNotFoundError,..})=>return Ok(false),Err(e)=>return Err(e)};
            if authority(&r,&guard.gateway_id,guard.authority_epoch).is_err() || !r["members"].as_array().is_some_and(|ms|ms.iter().any(|m|m["member_id"]==guard.member_id && m["profile"]==guard.profile && (m["target"].is_null() || (m["target"].is_object() && m["target"].get("kind").is_none_or(|v|v=="local"))))){return Ok(false)}
            if let Some(task)=&guard.task {
                if task.room_id()!=guard.room_id || !table_exists(c,"hosted_room_driver_tasks")? {return Ok(false)}
                return c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_driver_tasks WHERE room_id=? AND task_id=? AND thread_id=? AND turn_id=? AND execution_generation=? AND json_extract(payload_json,'$.target_profile')=? AND coalesce(json_extract(payload_json,'$.target_member_id'),json_extract(payload_json,'$.target_profile'))=? AND (status='running' OR (status='stopping' AND ?)))",params![guard.room_id,task.task_id(),task.thread_id(),task.turn_id(),guard.generation,guard.profile,guard.member_id,!matches!(operation,"submit"|"execute")],|r|r.get(0)).map_err(sql)
            }
            Ok(true)
        })
    }

    fn list_rooms(
        &self,
        placement: HostedPlacement,
        include_disbanded: bool,
        limit: i64,
        offset: i64,
    ) -> RoomResult<Vec<Object>> {
        self.with(placement,false,|c|{
            if offset<0||!(1..=rules::MAX_ROOM_LIST_LIMIT as i64).contains(&limit){return Err(invalid("invalid page"))}
            list(c,"SELECT room_id FROM hosted_rooms WHERE disbanded_at IS NULL OR ? ORDER BY updated_at DESC,room_id LIMIT ? OFFSET ?",params![include_disbanded,limit,offset])?.iter().map(|id|obj(room(c,id,include_disbanded)?)).collect()
        })
    }

    fn room_state(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        include_disbanded: bool,
    ) -> RoomResult<Object> {
        self.with(placement,false,|c|{
            let mut r=room(c,room_id,include_disbanded)?;
            if let Some(eid)=list(c,"SELECT event_id FROM hosted_room_events WHERE room_id=? AND kind='authority.claimed' AND authority_epoch=? ORDER BY seq DESC LIMIT 1",params![room_id,r["authority_epoch"].as_i64()])?.first(){r["authority_claim"]=event(c,room_id,eid)?.unwrap_or_default();}
            obj(r)
        })
    }

    fn read_events(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        since_seq: i64,
        limit: i64,
        include_disbanded: bool,
    ) -> RoomResult<Object> {
        self.with(placement,false,|c|{
            if since_seq<0||!(1..=rules::MAX_LOG_LIMIT as i64).contains(&limit){return Err(invalid("invalid page"))}
            let r=room(c,room_id,include_disbanded)?;
            let latest=r["latest_seq"].as_i64().unwrap();
            let mut page=json!({"events":[],"cursor":since_seq,"latest_seq":latest,"has_more":since_seq<latest,"authority":{"gateway_id":r["authority_gateway_id"],"epoch":r["authority_epoch"]}});
            let mut used=page.to_string().len();
            let mut cursor=since_seq;
            for eid in list(c,"SELECT event_id FROM hosted_room_events WHERE room_id=? AND seq>? ORDER BY seq LIMIT ?",params![room_id,since_seq,limit])?{
                let ev=event(c,room_id,&eid)?.ok_or_else(||invalid("missing event"))?;
                let seq=ev["seq"].as_i64().unwrap();
                if seq!=cursor+1{return Err(invalid("event gap"))}
                used+=ev.to_string().len()+1+seq.to_string().len()-cursor.to_string().len();
                if used>rules::MAX_LOG_PAGE_BYTES {if cursor==since_seq{return Err(invalid("event too large"))}break}
                page["events"].as_array_mut().unwrap().push(ev);
                cursor=seq;
            }
            page["cursor"]=json!(cursor);
            page["has_more"]=json!(cursor<latest);
            obj(page)
        })
    }

    fn probe_hosted_room(&self, placement: HostedPlacement, room_id: &str) -> RoomResult<bool> {
        if !self.path(placement).try_exists().map_err(invalid)? {
            return Ok(false);
        }
        self.with(placement, false, |c| {
            Ok(table_exists(c, "hosted_rooms")?
                && c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM hosted_rooms WHERE room_id=?)",
                    [room_id],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sql)?)
        })
    }

    fn group_chat_rooms(
        &self,
        placement: HostedPlacement,
        since: f64,
    ) -> RoomResult<GroupChatRooms> {
        self.with(placement,false,|c|{
            if !table_exists(c,"hosted_rooms")? {return Ok(GroupChatRooms{rooms:Vec::new(),retired_ids:BTreeSet::new()})}
            let retired_ids=list(c,"SELECT room_id FROM hosted_room_retired_ids",[])?.into_iter().collect();
            let mut s=c.prepare("SELECT room_id,disbanded_at IS NOT NULL,EXISTS(SELECT 1 FROM hosted_room_events e WHERE e.room_id=r.room_id AND kind='message.user' AND created_at>=?1),created_at>=?1,EXISTS(SELECT 1 FROM hosted_room_links l WHERE l.room_id=r.room_id) FROM hosted_rooms r ORDER BY room_id").map_err(sql)?;
            let rows=s.query_map([since],|r|Ok(GroupChatRoom{room_id:r.get(0)?,disbanded:r.get(1)?,active_since:r.get(2)?,created_since:r.get(3)?,linked:r.get(4)?})).map_err(sql)?;
            Ok(GroupChatRooms{rooms:rows.collect::<rusqlite::Result<_>>().map_err(sql)?,retired_ids})
        })
    }

    fn latest_event_payload(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        kind: &str,
        before_seq: Option<i64>,
    ) -> RoomResult<Option<Object>> {
        self.with(placement, false, |c| {
            latest(c, room_id, kind, before_seq)?.map(obj).transpose()
        })
    }

    fn event_by_id(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        event_id: &str,
    ) -> RoomResult<Option<Object>> {
        self.with(placement, false, |c| {
            event(c, room_id, event_id)?.map(obj).transpose()
        })
    }

    fn fenced_room_ids(&self, handoff_gateway_id: &str) -> RoomResult<BTreeSet<String>> {
        self.with(Shared,true,|c|Ok(list(c,"SELECT room_id FROM hosted_rooms WHERE authority_gateway_id=? AND disbanded_at IS NULL AND room_id NOT IN (SELECT room_id FROM hosted_room_gateway_handoffs)",[handoff_gateway_id])?.into_iter().collect()))
    }

    fn record_room_handoff(&self, room_ids: &[String], now: Option<f64>) -> RoomResult<()> {
        self.with(Shared,true,|c|{
            let t=time(now);
            for id in room_ids{c.execute("INSERT OR IGNORE INTO hosted_room_gateway_handoffs(room_id,handed_at) VALUES(?,?)",params![id,t]).map_err(sql)?;}
            Ok(())
        })
    }

    fn handed_room_ids(&self, handoff_gateway_id: &str) -> RoomResult<BTreeSet<String>> {
        self.with(Shared, false, |c| {
            Ok(list(
                c,
                "SELECT room_id FROM hosted_rooms WHERE authority_gateway_id=?",
                [handoff_gateway_id],
            )?
            .into_iter()
            .collect())
        })
    }

    fn import_fenced_rooms(
        &self,
        epoch: Option<i64>,
        room_ids: &[String],
        owner: &str,
        local_gateway_id: &str,
        handoff_gateway_id: &str,
        now: Option<f64>,
    ) -> RoomResult<i64> {
        self.with(Profile, true, |c| {
            if let Some(e) = epoch {
                check_epoch(c, e)?;
            }
            if owner.trim().is_empty() {
                return Err(deny());
            }
            let ids = copy_rows(c, &self.shared, Some(&room_ids.iter().cloned().collect()))?;
            let t = time(now);
            for id in &ids {
                let r = room(c, id, false)?;
                let e = r["authority_epoch"].as_i64().unwrap();
                let target = e
                    .checked_add(1)
                    .ok_or_else(|| invalid("authority exhausted"))?;
                transfer(
                    c,
                    id,
                    &format!("system:authority-claimed:{target}"),
                    handoff_gateway_id,
                    e,
                    local_gateway_id,
                    t,
                )?;
                let key = format!("{OWNER}{id}");
                c.execute(
                    "INSERT OR IGNORE INTO state_meta(key,value) VALUES(?,?)",
                    params![key, owner],
                )
                .map_err(sql)?;
                if meta(c, &key)?.as_deref() != Some(owner) {
                    return Err(deny());
                }
            }
            Ok(ids.len() as i64)
        })
    }
}

pub const ORDERED_DEPENDENT_TABLES: &[&str] = &[
    "hosted_room_policy_transcript_state",
    "hosted_room_policy_transcript",
    "hosted_room_policy_publications",
    "hosted_room_policy_watermarks",
    "hosted_room_policy_events",
    "hosted_room_policy_threads",
    "hosted_room_policy_cursors",
    "hosted_room_driver_tasks",
    "hosted_room_driver_leases",
    "hosted_room_remote_runs",
    "hosted_room_links",
    "hosted_room_peer_reservations",
    "hosted_room_events",
];
