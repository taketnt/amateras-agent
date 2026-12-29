use super::{_hosted_rooms_common::*, _hosted_store::HostedStore};
use crate::persistence::gateway::hosted_rooms::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
fn clock(now: Option<f64>) -> f64 {
    now.unwrap_or_else(crate::cron::jobs_time::now_epoch)
}
use crate::session_rules::hosted_rooms as rules;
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

fn scope(q: &RoomGrantClaims) -> RoomResult<String> {
    rules::room_grant_scope_key(&json!({"room_id":q.room_id,"home_install_id":q.home_install_id,"authority_gateway_id":q.authority_gateway_id,"authority_epoch":q.authority_epoch,"member_id":q.member_id,"target_install_id":q.target_install_id,"target_profile":q.target_profile})).map_err(invalid)
}
#[allow(clippy::too_many_arguments)]
fn owe(
    c: &Connection,
    id: &str,
    member: &str,
    url: &str,
    grant: &str,
    expires: f64,
    t: f64,
    held: bool,
) -> RoomResult<()> {
    let key = grant_digest(grant);
    if c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_owed_revokes WHERE room_id=? AND member_id=? AND grant_digest=?)",params![id,member,key],|r|r.get::<_,bool>(0)).map_err(sql)? {return Ok(())}
    c.execute(
        "DELETE FROM hosted_room_owed_revokes WHERE expires_at<=?",
        [t],
    )
    .map_err(sql)?;
    fenced_update(c,"INSERT INTO hosted_room_owed_revokes(room_id,member_id,grant_digest,target_url,grant,expires_at,next_attempt_at,created_at,held) SELECT ?1,?2,?3,?4,?5,?6,?7,?7,?8 WHERE (SELECT count(*) FROM hosted_room_owed_revokes WHERE room_id=?1 AND member_id=?2)<?9 AND (SELECT count(*) FROM hosted_room_owed_revokes)<?10",params![id,member,key,url,grant,expires.min(t+MAX_OWED_REVOKE_SECONDS as f64),t,held,MAX_OWED_REVOKES_PER_MEMBER as i64,MAX_OWED_REVOKES as i64],error(RoomErrorKind::OwedRevokesFullError,"revoke capacity reached"))
}

pub type SQLiteHostedRoomPeerRepository = HostedStore;
impl HostedRoomPeerRepository for HostedStore {
    fn upsert_room_link_record(
        &self,
        placement: HostedPlacement,
        record: &RoomLinkRecord,
        max_links: i64,
        hold_replaced: bool,
        repin_member: bool,
    ) -> RoomResult<()> {
        let q = record;
        self.with(placement,true,|c|{
            #[cfg(unix)] {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(self.path(placement),std::fs::Permissions::from_mode(0o600)).map_err(invalid)?;
            }
            let t=clock(None);
            let existing:Option<(String,String)>=c.query_row("SELECT target_url,grant FROM hosted_room_links WHERE room_id=? AND member_id=?",params![q.room_id,q.member_id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(sql)?;
            if let Some((url,grant))=existing{
                let expires=room_grant_hard_expiry(&grant,Some(t));
                if hold_replaced && grant!=q.grant && expires>room_grant_hard_expiry(&q.grant,Some(t)) {owe(c,&q.room_id,&q.member_id,&url,&grant,expires,t,true)?;}
            }else if c.query_row("SELECT count(*) FROM hosted_room_links",[],|r|r.get::<_,i64>(0)).map_err(sql)?>=max_links{return Err(invalid("link capacity exhausted"))}
            c.execute("INSERT OR REPLACE INTO hosted_room_links(room_id,member_id,target_url,target_profile,grant,catalog_json,cancellation_scope_id,trace_id,transport_security,status,updated_at,connection_id) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",params![q.room_id,q.member_id,q.target_url,q.target_profile,q.grant,q.catalog_json,q.cancellation_scope_id,q.trace_id,q.transport_security,q.status,q.updated_at,q.connection_id]).map_err(sql)?;
            c.execute("DELETE FROM hosted_room_owed_revokes WHERE room_id=? AND member_id=? AND grant_digest=? AND held=1",params![q.room_id,q.member_id,grant_digest(&q.grant)]).map_err(sql)?;
            if repin_member {
                let raw:String=c.query_row("SELECT members_json FROM hosted_rooms WHERE room_id=? AND disbanded_at IS NULL",[&q.room_id],|r|r.get(0)).map_err(sql)?;
                let roster:Vec<Value>=serde_json::from_str(&raw).map_err(invalid)?;
                if let Some(next)=rules::repin_peer_member(&roster,&q.member_id,&q.target_profile,&serde_json::from_str(&q.catalog_json).map_err(invalid)?).map_err(invalid)?{
                    let encoded=rules::validate_members(&json!(next)).map_err(invalid)?.1;
                    c.execute("UPDATE hosted_rooms SET members_json=?,revision=revision+1 WHERE room_id=?",params![encoded,q.room_id]).map_err(sql)?;
                }
            }
            Ok(())
        })
    }

    fn retire_room_link_records(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        owe_routes: bool,
        revoked_digests: Option<&[String]>,
        now: Option<f64>,
    ) -> RoomResult<i64> {
        self.with(placement,true,|c|{
            let t=clock(now);
            if owe_routes{
                for row in rows(c,"SELECT member_id,target_url,grant FROM hosted_room_links WHERE room_id=?",[room_id])?{
                    let grant=row["grant"].as_str().ok_or_else(||invalid("missing grant"))?;
                    owe(c,room_id,row["member_id"].as_str().unwrap_or(""),row["target_url"].as_str().unwrap_or(""),grant,room_grant_hard_expiry(grant,Some(t)),t,false)?;
                }
                c.execute("UPDATE hosted_room_owed_revokes SET held=0,next_attempt_at=? WHERE room_id=? AND held=1",params![t,room_id]).map_err(sql)?;
            }else if let Some(digests)=revoked_digests {
                for d in digests{c.execute("DELETE FROM hosted_room_owed_revokes WHERE room_id=? AND held=1 AND grant_digest=?",params![room_id,d]).map_err(sql)?;}
            }else{c.execute("DELETE FROM hosted_room_owed_revokes WHERE room_id=? AND held=1",[room_id]).map_err(sql)?;}
            Ok(c.execute("DELETE FROM hosted_room_links WHERE room_id=?",[room_id]).map_err(sql)? as i64)
        })
    }

    fn owe_room_grant_revoke(&self, request: OweRoomGrantRevokeRequest<'_>) -> RoomResult<()> {
        let q = request;
        self.with(q.placement, true, |c| {
            owe(
                c,
                q.room_id,
                q.member_id,
                q.target_url,
                q.grant,
                q.expires_at,
                clock(q.now),
                false,
            )
        })
    }

    fn hold_room_grant_revoke(&self, request: HoldRoomGrantRevokeRequest<'_>) -> RoomResult<()> {
        let q = request;
        self.with(q.placement, true, |c| {
            owe(
                c,
                q.room_id,
                q.member_id,
                q.target_url,
                q.grant,
                q.expires_at,
                clock(q.now),
                true,
            )
        })
    }

    fn settle_room_grant_revoke(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        member_id: &str,
        grant_digest: &str,
        retry_at: Option<f64>,
    ) -> RoomResult<()> {
        self.with(placement,true,|c|{
            if let Some(t)=retry_at {c.execute("UPDATE hosted_room_owed_revokes SET attempts=attempts+1,next_attempt_at=? WHERE room_id=? AND member_id=? AND grant_digest=?",params![t,room_id,member_id,grant_digest]).map_err(sql)?;}
            else{c.execute("DELETE FROM hosted_room_owed_revokes WHERE room_id=? AND member_id=? AND grant_digest=?",params![room_id,member_id,grant_digest]).map_err(sql)?;}
            Ok(())
        })
    }

    fn drop_remote_run_receipt(
        &self,
        placement: HostedPlacement,
        identity: &RemoteRunIdentity,
        run_id: &str,
    ) -> RoomResult<bool> {
        self.with(placement,true,|c|Ok(c.execute("DELETE FROM hosted_room_remote_runs WHERE room_id=? AND home_install_id=? AND authority_gateway_id=? AND authority_epoch=? AND member_id=? AND target_install_id=? AND target_profile=? AND task_id=? AND execution_generation=? AND run_id=?",params![identity.room_id,identity.home_install_id,identity.authority_gateway_id,identity.authority_epoch,identity.member_id,identity.target_install_id,identity.target_profile,identity.task_id,identity.execution_generation,run_id]).map_err(sql)?==1))
    }

    fn update_room_link_status(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        member_id: &str,
        status: &str,
        now: Option<f64>,
    ) -> RoomResult<bool> {
        self.with(placement,true,|c|Ok(c.execute("UPDATE hosted_room_links SET status=?,updated_at=? WHERE room_id=? AND member_id=?",params![status,clock(now),room_id,member_id]).map_err(sql)?==1))
    }

    fn delete_room_link_records(
        &self,
        placement: HostedPlacement,
        room_id: &str,
    ) -> RoomResult<i64> {
        self.with(placement, true, |c| {
            Ok(
                c.execute("DELETE FROM hosted_room_links WHERE room_id=?", [room_id])
                    .map_err(sql)? as i64,
            )
        })
    }

    fn revoke_room_grant_scope(
        &self,
        placement: HostedPlacement,
        claims: &RoomGrantClaims,
        expires_at: f64,
        now: Option<f64>,
    ) -> RoomResult<()> {
        self.with(placement,true,|c|{
            let t=clock(now);
            let q=claims;
            c.execute("DELETE FROM hosted_room_revoked_grants WHERE expires_at<=?",[t]).map_err(sql)?;
            c.execute("INSERT INTO hosted_room_revoked_grants VALUES(?,?,?) ON CONFLICT(scope_key) DO UPDATE SET expires_at=max(expires_at,excluded.expires_at),revoked_before=max(revoked_before,excluded.revoked_before)",params![scope(q)?,expires_at,t]).map_err(sql)?;
            c.execute("UPDATE hosted_room_peer_reservations SET revoked_at=?1,updated_at=?1 WHERE room_id=?2 AND member_id=?3 AND target_profile=?4 AND authority_gateway_id=?5 AND authority_epoch=?6",params![t,q.room_id,q.member_id,q.target_profile,q.authority_gateway_id,q.authority_epoch]).map_err(sql)?;
            Ok(())
        })
    }

    fn reserve_peer_room(
        &self,
        placement: HostedPlacement,
        claims: &RoomGrantClaims,
        expires_at: f64,
        now: Option<f64>,
    ) -> RoomResult<()> {
        self.with(placement,true,|c|{
            let t=clock(now);
            let q=claims;
            scope(q)?;
            c.execute("DELETE FROM hosted_room_peer_reservations WHERE expires_at<=?",[t]).map_err(sql)?;
            if c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_peer_reservations WHERE room_id=?1 AND target_profile=?2 AND (revoked_at IS NULL OR member_id=?3) AND (authority_epoch>?4 OR (authority_epoch=?4 AND authority_gateway_id<>?5)))",params![q.room_id,q.target_profile,q.member_id,q.authority_epoch,q.authority_gateway_id],|r|r.get::<_,bool>(0)).map_err(sql)?{return Err(error(RoomErrorKind::AuthorityConflictError,"peer reservation superseded"))}
            c.execute("UPDATE hosted_room_peer_reservations SET revoked_at=?1,updated_at=?1 WHERE room_id=?2 AND target_profile=?3 AND authority_epoch<?4 AND revoked_at IS NULL",params![t,q.room_id,q.target_profile,q.authority_epoch]).map_err(sql)?;
            c.execute("INSERT INTO hosted_room_peer_reservations(room_id,member_id,target_profile,authority_gateway_id,authority_epoch,expires_at,revoked_at,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,NULL,?7,?7) ON CONFLICT(room_id,member_id,target_profile) DO UPDATE SET authority_gateway_id=excluded.authority_gateway_id,authority_epoch=excluded.authority_epoch,expires_at=max(expires_at,excluded.expires_at),updated_at=excluded.updated_at,revoked_at=NULL",params![q.room_id,q.member_id,q.target_profile,q.authority_gateway_id,q.authority_epoch,expires_at,t]).map_err(sql)?;
            Ok(())
        })
    }

    fn upsert_remote_run_receipt(
        &self,
        placement: HostedPlacement,
        receipt: &RemoteRunReceipt,
        now: Option<f64>,
    ) -> RoomResult<()> {
        self.with(placement,true,|c|{
            let t=clock(now);
            let q=receipt;
            fenced_update(c,"INSERT INTO hosted_room_remote_runs(room_id,home_install_id,authority_gateway_id,authority_epoch,member_id,target_install_id,target_profile,task_id,execution_generation,run_id,session_id,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(room_id,home_install_id,authority_gateway_id,authority_epoch,member_id,target_install_id,target_profile,task_id,execution_generation) DO UPDATE SET updated_at=excluded.updated_at WHERE run_id=excluded.run_id AND session_id=excluded.session_id",params![q.room_id,q.home_install_id,q.authority_gateway_id,q.authority_epoch,q.member_id,q.target_install_id,q.target_profile,q.task_id,q.execution_generation,q.run_id,q.session_id,t,t],invalid("conflicting remote run receipt"))?;
            let _=super::_hosted_work::capture_transition_locked(c,&q.room_id);
            Ok(())
        })
    }

    fn list_room_link_records(&self, placement: HostedPlacement) -> RoomResult<Vec<Object>> {
        self.with(placement, false, |c| {
            rows(
                c,
                "SELECT * FROM hosted_room_links ORDER BY room_id,member_id",
                [],
            )
        })
    }

    fn room_grant_is_revoked(
        &self,
        placement: HostedPlacement,
        claims: &RoomGrantClaims,
        now: Option<f64>,
    ) -> RoomResult<bool> {
        self.with(placement,false,|c|c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_revoked_grants WHERE scope_key=? AND expires_at>? AND revoked_before>=?)",params![scope(claims)?,clock(now),claims.issued_at],|r|r.get(0)).map_err(sql))
    }

    fn peer_room_grant_is_current(
        &self,
        placement: HostedPlacement,
        claims: &RoomGrantClaims,
        now: Option<f64>,
    ) -> RoomResult<bool> {
        self.with(placement,false,|c|c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_peer_reservations WHERE room_id=? AND member_id=? AND target_profile=? AND authority_gateway_id=? AND authority_epoch=? AND expires_at>? AND revoked_at IS NULL)",params![claims.room_id,claims.member_id,claims.target_profile,claims.authority_gateway_id,claims.authority_epoch,clock(now)],|r|r.get(0)).map_err(sql))
    }

    fn probe_peer_room_reservation(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        target_profile: &str,
        now: Option<f64>,
    ) -> RoomResult<bool> {
        self.with(placement,false,|c|c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_peer_reservations WHERE room_id=? AND target_profile=? AND expires_at>? AND revoked_at IS NULL)",params![room_id,target_profile,clock(now)],|r|r.get(0)).map_err(sql))
    }

    fn remote_run_receipt(
        &self,
        placement: HostedPlacement,
        identity: &RemoteRunIdentity,
    ) -> RoomResult<Option<Object>> {
        self.with(placement,false,|c|Ok(rows(c,"SELECT * FROM hosted_room_remote_runs WHERE room_id=? AND home_install_id=? AND authority_gateway_id=? AND authority_epoch=? AND member_id=? AND target_install_id=? AND target_profile=? AND task_id=? AND execution_generation=?",params![identity.room_id,identity.home_install_id,identity.authority_gateway_id,identity.authority_epoch,identity.member_id,identity.target_install_id,identity.target_profile,identity.task_id,identity.execution_generation])?.pop()))
    }

    fn room_has_peer_obligations(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        now: Option<f64>,
    ) -> RoomResult<bool> {
        self.with(placement,false,|c|c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_links WHERE room_id=?1 UNION ALL SELECT 1 FROM hosted_room_owed_revokes WHERE room_id=?1 AND expires_at>?2)",params![room_id,clock(now)],|r|r.get(0)).map_err(sql))
    }

    fn owes_room_grant_revokes(&self, placement: HostedPlacement) -> RoomResult<bool> {
        self.with(placement, false, |c| {
            c.query_row(
                "SELECT EXISTS(SELECT 1 FROM hosted_room_owed_revokes)",
                params![],
                |r| r.get(0),
            )
            .map_err(sql)
        })
    }

    fn due_room_grant_revokes(
        &self,
        placement: HostedPlacement,
        limit: i64,
        now: Option<f64>,
    ) -> RoomResult<Vec<Object>> {
        self.with(placement,true,|c|{
            let t=clock(now);
            c.execute("DELETE FROM hosted_room_owed_revokes WHERE expires_at<=?",[t]).map_err(sql)?;
            rows(c,"SELECT room_id,member_id,grant_digest,target_url,grant,attempts FROM hosted_room_owed_revokes WHERE held=0 AND next_attempt_at<=? AND expires_at>? ORDER BY next_attempt_at,created_at LIMIT ?",params![t,t,limit.max(0)])
        })
    }

    fn held_room_grant_revokes(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        now: Option<f64>,
    ) -> RoomResult<Vec<Object>> {
        self.with(placement,true,|c|{
            let t=clock(now);
            c.execute("DELETE FROM hosted_room_owed_revokes WHERE room_id=? AND held=1 AND expires_at<=?",params![room_id,t]).map_err(sql)?;
            rows(c,"SELECT target_url,grant FROM hosted_room_owed_revokes WHERE room_id=? AND held=1 AND expires_at>?",params![room_id,t])
        })
    }
}
