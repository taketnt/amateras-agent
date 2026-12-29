use super::{_hosted_rooms_common::*, _hosted_store::HostedStore};
use crate::persistence::gateway::hosted_rooms::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
fn clock(now: Option<f64>) -> f64 {
    now.unwrap_or_else(crate::cron::jobs_time::now_epoch)
}
use crate::session_rules::hosted_attachments as rules;
use sha2::{Digest, Sha256};
use RoomErrorKind::{
    AttachmentConflictError, AttachmentIntegrityError, AttachmentNotFoundError,
    AttachmentQuotaError,
};
const SCHEMA: &str = r#"CREATE TABLE IF NOT EXISTS hosted_room_attachment_blobs (
                blob_id TEXT PRIMARY KEY,
                sha256 TEXT NOT NULL UNIQUE,
                size INTEGER NOT NULL CHECK (size > 0),
                ref_count INTEGER NOT NULL CHECK (ref_count > 0),
                created_at REAL NOT NULL
            );
CREATE TABLE IF NOT EXISTS hosted_room_attachments (
                attachment_id TEXT PRIMARY KEY,
                upload_id TEXT NOT NULL,
                room_id TEXT NOT NULL,
                event_id TEXT,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                size INTEGER NOT NULL CHECK (size > 0),
                mime TEXT NOT NULL,
                sha256 TEXT NOT NULL,
                blob_id TEXT NOT NULL,
                recipient_member_ids_json TEXT NOT NULL DEFAULT '[]',
                viewer_access INTEGER NOT NULL DEFAULT 0 CHECK (viewer_access IN (0, 1)),
                state TEXT NOT NULL CHECK (state IN ('uploaded', 'committed', 'disbanded')),
                created_at REAL NOT NULL,
                updated_at REAL NOT NULL,
                expires_at REAL,
                UNIQUE (room_id, upload_id),
                FOREIGN KEY (blob_id) REFERENCES hosted_room_attachment_blobs(blob_id)
            );
CREATE INDEX IF NOT EXISTS idx_hosted_room_attachments_room_state
               ON hosted_room_attachments(room_id, state, created_at);
CREATE INDEX IF NOT EXISTS idx_hosted_room_attachments_expiry
               ON hosted_room_attachments(expires_at);
CREATE INDEX IF NOT EXISTS idx_hosted_room_attachments_event
               ON hosted_room_attachments(room_id, event_id);
CREATE TABLE IF NOT EXISTS hosted_room_attachment_bytes(blob_id TEXT PRIMARY KEY,data BLOB NOT NULL,FOREIGN KEY(blob_id) REFERENCES hosted_room_attachment_blobs(blob_id) ON DELETE CASCADE)"#;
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

fn absent() -> HostedRoomError {
    error(AttachmentNotFoundError, "attachment unavailable")
}
fn conflict() -> HostedRoomError {
    error(AttachmentConflictError, "attachment commitment conflict")
}
fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn init(c: &Connection, t: f64) -> RoomResult<()> {
    c.execute_batch(SCHEMA).map_err(sql)?;
    for (col, decl) in [
        ("catalog_name", "TEXT NOT NULL DEFAULT ''"),
        ("viewer_access", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !table_columns(c, "hosted_room_attachments")?.contains(col) {
            c.execute_batch(&format!(
                "ALTER TABLE hosted_room_attachments ADD COLUMN {col} {decl}"
            ))
            .map_err(sql)?;
        }
    }
    c.execute("UPDATE hosted_room_attachments SET state='disbanded',expires_at=min(coalesce(expires_at,?1),?1) WHERE state!='disbanded' AND room_id IN (SELECT room_id FROM hosted_room_retired_ids)",[t+rules::DISBANDED_GRACE_SECONDS as f64]).map_err(sql)?;
    c.execute("DELETE FROM hosted_room_attachments WHERE expires_at<=? AND blob_id IN (SELECT blob_id FROM hosted_room_attachment_bytes)",[t]).map_err(sql)?;
    c.execute_batch("DELETE FROM hosted_room_attachment_blobs WHERE blob_id IN (SELECT blob_id FROM hosted_room_attachment_bytes) AND NOT EXISTS(SELECT 1 FROM hosted_room_attachments a WHERE a.blob_id=hosted_room_attachment_blobs.blob_id);
    UPDATE hosted_room_attachment_blobs SET ref_count=(SELECT count(*) FROM hosted_room_attachments a WHERE a.blob_id=hosted_room_attachment_blobs.blob_id) WHERE blob_id IN (SELECT blob_id FROM hosted_room_attachment_bytes)").map_err(sql)?;
    Ok(())
}
fn manifest(r: &Object) -> Value {
    json!({"attachment_id":r["attachment_id"],"name":r["name"],"size":r["size"],"mime":r["mime"],"kind":r["kind"]})
}
fn metadata(mut r: Object, replay: bool) -> Object {
    r.retain(|k, v| {
        matches!(
            k.as_str(),
            "attachment_id"
                | "name"
                | "size"
                | "mime"
                | "kind"
                | "sha256"
                | "state"
                | "created_at"
                | "event_id"
        ) && !v.is_null()
    });
    r.insert("idempotent".into(), json!(replay));
    r
}
fn find(c: &Connection, id: &str, key: &str, t: f64) -> RoomResult<Object> {
    rows(c,"SELECT * FROM hosted_room_attachments WHERE room_id=? AND attachment_id=? AND state!='disbanded' AND (expires_at IS NULL OR expires_at>?) AND NOT EXISTS(SELECT 1 FROM hosted_room_retired_ids WHERE room_id=hosted_room_attachments.room_id)",params![id,key,t])?.pop().ok_or_else(absent)
}
fn published(c: &Connection, id: &str, eid: &str, item: &Value) -> RoomResult<bool> {
    let raw:Option<String>=c.query_row("SELECT payload_json FROM hosted_room_events WHERE room_id=? AND event_id=? AND kind IN ('message.user','message.member')",params![id,eid],|r|r.get(0)).optional().map_err(sql)?;
    let Some(raw) = raw else { return Ok(false) };
    Ok(
        serde_json::from_str::<Value>(&raw).map_err(invalid)?["attachments"]
            .as_array()
            .is_some_and(|a| a.contains(item)),
    )
}
fn authorized(
    c: &Connection,
    id: &str,
    key: &str,
    recipient: Option<&str>,
    eid: Option<&str>,
    viewer: bool,
    t: f64,
) -> RoomResult<Object> {
    let r = find(c, id, key, t)?;
    let owner = r["event_id"].as_str().ok_or_else(absent)?;
    if r["state"] != "committed" || eid.is_some_and(|v| v != owner) {
        return Err(absent());
    }
    if r["viewer_access"] == 1 && !published(c, id, owner, &manifest(&r))? {
        return Err(absent());
    }
    let recipients: Vec<String> =
        serde_json::from_str(r["recipient_member_ids_json"].as_str().ok_or_else(absent)?)
            .map_err(invalid)?;
    if viewer {
        if r["viewer_access"] != 1 {
            return Err(absent());
        }
    } else if !recipient.is_some_and(|m| recipients.iter().any(|s| s == m)) {
        return Err(absent());
    }
    Ok(r)
}
fn bytes(c: &Connection, r: Object) -> RoomResult<AttachmentData> {
    let data: Vec<u8> = c
        .query_row(
            "SELECT data FROM hosted_room_attachment_bytes WHERE blob_id=? AND length(data)<=?",
            params![r["blob_id"].as_str(), rules::MAX_ATTACHMENT_BYTES as i64],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql)?
        .ok_or_else(absent)?;
    if r["size"] != data.len() as u64 || r["sha256"] != digest(&data) {
        return Err(error(
            AttachmentIntegrityError,
            "attachment integrity failure",
        ));
    }
    Ok(AttachmentData {
        attachment: metadata(r, false),
        data,
    })
}
pub fn retain_message_attachments(
    c: &Connection,
    id: &str,
    eid: &str,
    items: &Value,
    t: f64,
) -> RoomResult<()> {
    for item in rules::validate_manifest(items).map_err(invalid)? {
        let key = item["attachment_id"].as_str().ok_or_else(absent)?;
        let r = find(c, id, key, t)?;
        if r["state"] != "committed"
            || r["viewer_access"] != 1
            || r["event_id"] != eid
            || manifest(&r) != item
        {
            return Err(error(
                RoomErrorKind::EventAttachmentConflictError,
                "attachment changed before publication",
            ));
        }
        c.execute(
            "UPDATE hosted_room_attachments SET expires_at=NULL,updated_at=? WHERE attachment_id=?",
            params![t, key],
        )
        .map_err(sql)?;
    }
    Ok(())
}

pub type SQLiteHostedRoomAttachmentRepository = HostedStore;
impl HostedRoomAttachmentRepository for HostedStore {
    fn prepare(&self, placement: HostedPlacement, now: Option<f64>) -> RoomResult<()> {
        self.with(placement, true, |c| init(c, clock(now)))
    }

    fn put(&self, request: PutRequest<'_>) -> RoomResult<Object> {
        let q = request;
        let t = clock(q.now);
        let n = q.data.len() as u64;
        if n == 0 || n > rules::MAX_ATTACHMENT_BYTES {
            return Err(invalid("invalid attachment size"));
        }
        let hash = digest(q.data);
        self.with(q.placement,true,|c|{
            init(c,t)?;
            if c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_room_retired_ids WHERE room_id=?)",[q.room_id],|r|r.get::<_,bool>(0)).map_err(sql)?{return Err(absent())}
            if let Some(r)=rows(c,"SELECT * FROM hosted_room_attachments WHERE room_id=? AND upload_id=?",params![q.room_id,q.upload_id])?.pop(){
                if r["kind"]!=q.kind || r["name"]!=q.name || r["mime"]!=q.mime || r["sha256"]!=hash || r["size"]!=n{return Err(conflict())}
                return Ok(metadata(r,true))
            }
            for (query,count,limit) in [
                ("SELECT count(*),0 FROM hosted_room_attachments WHERE ?1 IS NOT NULL",rules::MAX_GATEWAY_ATTACHMENT_COUNT,u64::MAX),
                ("SELECT count(*),coalesce(sum(size),0) FROM hosted_room_attachments WHERE room_id=?1",rules::MAX_ROOM_ATTACHMENT_COUNT,rules::MAX_ROOM_ATTACHMENT_BYTES),
                ("SELECT count(*),coalesce(sum(size),0) FROM hosted_room_attachments WHERE room_id=?1 AND state='uploaded'",rules::MAX_ROOM_UNCOMMITTED_COUNT,rules::MAX_ROOM_UNCOMMITTED_BYTES)]{
                let (total,used):(i64,i64)=c.query_row(query,[q.room_id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(sql)?;
                if total>=count as i64 || used as u64+n>limit{return Err(error(AttachmentQuotaError,"attachment quota exhausted"))}
            }
            let key:String=c.query_row("SELECT 'att_'||lower(hex(randomblob(16)))",[],|r|r.get(0)).map_err(sql)?;
            rules::validate_manifest(&json!([{"attachment_id":key,"name":q.name,"kind":q.kind,"mime":q.mime,"size":n}])).map_err(invalid)?;
            let blob=if let Some(b)=c.query_row("SELECT blob_id FROM hosted_room_attachment_blobs WHERE sha256=?",[&hash],|r|r.get::<_,String>(0)).optional().map_err(sql)?{
                fenced_update(c,"UPDATE hosted_room_attachment_blobs SET ref_count=ref_count+1 WHERE blob_id=?1 AND EXISTS(SELECT 1 FROM hosted_room_attachment_bytes WHERE blob_id=?1 AND data=?2)",params![b,q.data],conflict())?;
                b
            }else{
                let b:String=c.query_row("SELECT 'blob_'||lower(hex(randomblob(16)))",[],|r|r.get(0)).map_err(sql)?;
                fenced_update(c,"INSERT INTO hosted_room_attachment_blobs(blob_id,sha256,size,ref_count,created_at) SELECT ?1,?2,?3,1,?4 WHERE (SELECT coalesce(sum(size),0) FROM hosted_room_attachment_blobs)+?3<=?5",params![b,hash,n as i64,t,rules::MAX_GATEWAY_BLOB_BYTES as i64],error(AttachmentQuotaError,"blob quota exhausted"))?;
                c.execute("INSERT INTO hosted_room_attachment_bytes VALUES(?,?)",params![b,q.data]).map_err(sql)?;
                b
            };
            c.execute("INSERT INTO hosted_room_attachments(attachment_id,upload_id,room_id,kind,name,catalog_name,size,mime,sha256,blob_id,state,created_at,updated_at,expires_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'uploaded',?11,?11,?12)",params![key,q.upload_id,q.room_id,q.kind,q.name,rules::fold_catalog_text(q.name),n as i64,q.mime,hash,blob,t,t+rules::UNCOMMITTED_TTL_SECONDS as f64]).map_err(sql)?;
            Ok(metadata(find(c,q.room_id,&key,t)?,false))
        })
    }

    fn commit_message_with_receipt(
        &self,
        request: CommitMessageWithReceiptRequest<'_>,
    ) -> RoomResult<AttachmentCommit> {
        let q = request;
        let t = clock(q.now);
        let mut recipients = q.recipient_member_ids.to_vec();
        recipients.sort();
        let recipients = json!(recipients).to_string();
        let expiry = if q.hold_until_event {
            Some(t + rules::UNCOMMITTED_TTL_SECONDS as f64)
        } else {
            q.retention_seconds.map(|s| s + t)
        };
        let items = rules::validate_manifest(&json!(q.manifest)).map_err(invalid)?;
        self.with(q.placement,true,|c|{
            init(c,t)?;
            let mut transitioned=vec![];
            for item in items{
                let key=item["attachment_id"].as_str().ok_or_else(absent)?;
                let r=find(c,q.room_id,key,t)?;
                if manifest(&r)!=item{return Err(conflict())}
                if r["state"]=="committed"{
                    if r["event_id"]!=q.event_id||r["recipient_member_ids_json"]!=recipients||r["viewer_access"]!=i64::from(q.viewer_access){return Err(conflict())}
                    continue
                }
                fenced_update(c,"UPDATE hosted_room_attachments SET event_id=?,recipient_member_ids_json=?,viewer_access=?,state='committed',updated_at=?,expires_at=? WHERE attachment_id=? AND state='uploaded'",params![q.event_id,recipients,q.viewer_access,t,expiry,key],conflict())?;
                transitioned.push(key.into());
            }
            Ok((q.manifest.to_vec(),transitioned))
        })
    }

    fn abort_message_commit(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        event_id: &str,
        attachment_ids: &[String],
        now: Option<f64>,
    ) -> RoomResult<i64> {
        self.with(placement,true,|c|{
            let t=clock(now);
            let mut count=0;
            for key in attachment_ids {
                let Some(r)=rows(c,"SELECT * FROM hosted_room_attachments WHERE attachment_id=? AND room_id=? AND event_id=? AND state='committed'",params![key,room_id,event_id])?.pop() else{continue};
                if !published(c,room_id,event_id,&manifest(&r))?{
                    count+=c.execute("UPDATE hosted_room_attachments SET event_id=NULL,recipient_member_ids_json='[]',viewer_access=0,state='uploaded',updated_at=?,expires_at=? WHERE attachment_id=?",params![t,t+rules::UNCOMMITTED_TTL_SECONDS as f64,key]).map_err(sql)? as i64;
                }
            }
            Ok(count)
        })
    }

    fn read(&self, request: ReadRequest<'_>) -> RoomResult<AttachmentData> {
        let q = request;
        self.with(q.placement, false, |c| {
            bytes(
                c,
                authorized(
                    c,
                    q.room_id,
                    q.attachment_id,
                    q.recipient_member_id,
                    q.event_id,
                    q.viewer,
                    clock(q.now),
                )?,
            )
        })
    }

    fn describe(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        attachment_id: &str,
        recipient_member_id: &str,
        event_id: &str,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        self.with(placement, false, |c| {
            Ok(metadata(
                authorized(
                    c,
                    room_id,
                    attachment_id,
                    Some(recipient_member_id),
                    Some(event_id),
                    false,
                    clock(now),
                )?,
                false,
            ))
        })
    }

    fn read_range(&self, request: ReadRangeRequest<'_>) -> RoomResult<AttachmentData> {
        let q = request;
        if q.offset < 0 || q.length <= 0 {
            return Err(invalid("invalid attachment range"));
        }
        self.with(q.placement, false, |c| {
            let mut data = bytes(
                c,
                authorized(
                    c,
                    q.room_id,
                    q.attachment_id,
                    Some(q.recipient_member_id),
                    Some(q.event_id),
                    false,
                    clock(q.now),
                )?,
            )?;
            if q.offset >= data.data.len() as i64 {
                return Err(invalid("range past end"));
            }
            let end = q
                .offset
                .saturating_add(q.length)
                .min(data.data.len() as i64);
            data.data = data.data[q.offset as usize..end as usize].to_vec();
            Ok(data)
        })
    }

    fn read_viewer(&self, request: ReadViewerRequest<'_>) -> RoomResult<AttachmentData> {
        let q = request;
        let verify = |c: &Connection| -> RoomResult<Object> {
            if !c.query_row("SELECT EXISTS(SELECT 1 FROM hosted_rooms WHERE room_id=? AND authority_gateway_id=? AND authority_epoch=? AND disbanded_at IS NULL)",params![q.room_id,q.authority_gateway_id,q.authority_epoch],|r|r.get::<_,bool>(0)).map_err(sql)?{return Err(absent())}
            for table in ["hosted_room_quarantine", "hosted_room_disband_fences"] {
                if table_exists(c, table)?
                    && c.query_row(
                        &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE room_id=?)"),
                        [q.room_id],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(sql)?
                {
                    return Err(absent());
                }
            }
            authorized(
                c,
                q.room_id,
                q.attachment_id,
                q.recipient_member_id,
                q.event_id,
                true,
                clock(q.now),
            )
        };
        let data = self.with(q.placement, false, |c| bytes(c, verify(c)?))?;
        if metadata(self.with(q.placement, false, verify)?, false) != data.attachment {
            return Err(absent());
        }
        Ok(data)
    }
}
