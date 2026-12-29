//! Transactional SQLite implementation of the durable admission repository.
use super::{_admission_owner as owner, _admission_store::*, _queue_hold as holds, _runtime};
use crate::persistence::{
    authority::admissions::*,
    core::errors::PersistenceError,
    sqlite::{
        conversation::_store::{
            media, terminal,
            turn_clock::{ensure_turn_clock_schema, sync_turn_clock},
        },
        workers::_receipt::{WorkerError, WorkerResult},
    },
};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub fn ensure_admission_schema(db: &Connection) -> rusqlite::Result<()> {
    ensure_turn_clock_schema(db)?;
    db.execute_batch("CREATE INDEX IF NOT EXISTS admission_execution ON session_admissions(target_session_id,owner_epoch,generation,status);
    CREATE INDEX IF NOT EXISTS admission_requests ON session_admissions(principal_id,request_id);
    CREATE INDEX IF NOT EXISTS admission_owners ON session_admissions(status,owner_epoch);")
}
fn translate(err: WorkerError) -> PersistenceError {
    match err {
        WorkerError::Refusal(r) => r.into(),
        WorkerError::Database(e) => crate::persistence::sqlite::_backend::translate(e),
        WorkerError::Json(e) => PersistenceError::CorruptStoreError(e.to_string()),
        WorkerError::CooldownRestoreRefused(s) => PersistenceError::PermanentStoreError(s),
        WorkerError::Unavailable(s) => PersistenceError::StoreUnavailable(s.into()),
    }
}
pub struct SQLiteAdmissionRepository<'a> {
    db: &'a Connection,
}
impl<'a> SQLiteAdmissionRepository<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self { db }
    }
    fn run<T>(
        &self,
        write: bool,
        epoch: Option<i64>,
        f: impl FnOnce(&Transaction<'_>) -> WorkerResult<T>,
    ) -> ResultRow<T> {
        let mode = if write {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        };
        let tx = Transaction::new_unchecked(self.db, mode)
            .map_err(crate::persistence::sqlite::_backend::translate)?;
        if let Some(e) = epoch {
            _runtime::epoch(&tx, e)?;
        }
        let value = f(&tx).map_err(translate)?;
        tx.commit()
            .map_err(crate::persistence::sqlite::_backend::translate)?;
        Ok(value)
    }
}
fn history(db: &Connection, refs: &[Object], after: i64) -> WorkerResult<(i64, HashSet<String>)> {
    let mut q = db.prepare("SELECT rowid,body FROM messages WHERE rowid>? ORDER BY rowid")?;
    let mut cursor = q.query([after])?;
    let mut mark = after;
    let mut paths = HashSet::new();
    while let Some(row) = cursor.next()? {
        mark = row.get(0)?;
        let raw: String = row.get(1)?;
        for p in refs
            .iter()
            .filter_map(|r| r.get("path").and_then(Value::as_str))
        {
            if raw.contains(p) || raw.contains(serde_json::to_string(p)?.trim_matches('"')) {
                paths.insert(p.to_string());
            }
        }
    }
    Ok((mark, paths))
}
const CANDIDATES:&str="status='terminal' AND principal_id='api' AND
    ((json_type(payload_json,'$.api_turn_v1.media') IS NOT NULL AND instr(payload_json,'data:image/')>0) OR
    (json_type(payload_json,'$.api_turn_v1.history')='array' AND request_id NOT LIKE 'responses:%') OR
    (json_type(payload_json,'$.api_turn_v1') IS NOT NULL AND instr(payload_json,'input_audio')>0))";

impl AdmissionRepository for SQLiteAdmissionRepository<'_> {
    type HostedMemberGuard = ();
    fn admit(
        &self,
        request: Admit<'_, Self::HostedMemberGuard>,
    ) -> ResultRow<(AdmissionRecord, bool)> {
        let mut request = request;
        if let Some(h) = request.hold_result.as_deref_mut() {
            *h = AdmissionHold::default();
        }
        let (row, created, hold) = self.run(true, Some(request.epoch), |tx| admit(tx, &request))?;
        if let Some(h) = request.hold_result {
            *h = hold;
        }
        Ok((row, created))
    }
    fn claim(
        &self,
        epoch: i64,
        session: &str,
        gate: AdmissionGate<'_>,
        head: Head<'_>,
        batch: &[String],
    ) -> ResultRow<Claim> {
        self.run(true, Some(epoch), |tx| {
            claim(tx, epoch, session, gate, head, batch)
        })
    }
    fn return_claim(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        queued_epoch: Option<i64>,
        batch: Option<&ReturnedBatch>,
    ) -> ResultRow<AdmissionRecord> {
        self.run(true, Some(epoch), |tx| {
            owner::give_back(tx, epoch, id, generation, queued_epoch, batch)
        })
    }
    fn settle(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        decision: Settle,
    ) -> ResultRow<AdmissionRecord> {
        self.run(true, Some(epoch), |tx| {
            owner::settle(tx, epoch, id, generation, decision)
        })
    }
    fn cancel(&self, epoch: i64, id: &str) -> ResultRow<AdmissionRecord> {
        self.run(true,Some(epoch),|tx|{
            let a=require(tx,id)?;
            if a.status==AdmissionStatus::Unknown{return Err(fail("unknown_execution"))}
            if a.status==AdmissionStatus::Started || a.outcome.as_deref()==Some("steering"){return Err(fail("stale_generation"))}
            tx.execute("UPDATE session_admissions SET status='terminal',outcome='cancelled' WHERE admission_id=? AND status='queued'",[id])?;
            require(tx,id)
        })
    }
    fn hold_queue(
        &self,
        epoch: i64,
        session: &str,
        requests: &[String],
    ) -> ResultRow<HashSet<String>> {
        self.run(true, Some(epoch), |tx| {
            session_generation(tx, session)?;
            for r in requests {
                valid(r)?;
            }
            Ok(holds::add_held(tx, session, requests.iter().cloned())?
                .into_iter()
                .collect())
        })
    }
    fn release_queue_hold(&self, epoch: i64, session: &str) -> ResultRow<bool> {
        self.run(true, Some(epoch), |tx| {
            session_generation(tx, session)?;
            Ok(holds::release_hold(tx, session)?)
        })
    }
    fn steer(&self, epoch: i64, id: &str, generation: i64) -> ResultRow<(AdmissionRecord, bool)> {
        self.run(true,Some(epoch),|tx|{
            let a=require(tx,id)?;
            if steer_replayed(a.status,a.outcome.as_deref()){return Ok((a,false))}
            if a.status!=AdmissionStatus::Queued{return Err(fail("admission_started"))}
            if rows(tx,"target_session_id=? AND status='started' AND owner_epoch=? AND generation=?",params![a.target_session_id,epoch,generation])?.is_empty(){return Err(fail("session_idle"))}
            tx.execute("UPDATE session_admissions SET status='terminal',outcome='steering',owner_epoch=?,generation=? WHERE admission_id=?",params![epoch,generation,id])?;
            Ok((require(tx,id)?,true))
        })
    }
    fn revert_steer(&self, epoch: i64, id: &str, generation: i64) -> ResultRow<bool> {
        self.run(true,Some(epoch),|tx|{
            Ok(tx.execute("UPDATE session_admissions SET status='queued',outcome=NULL,generation=NULL WHERE admission_id=? AND status='terminal' AND outcome='steering' AND owner_epoch=? AND generation=?",params![id,epoch,generation])?==1)
        })
    }
    fn send_next(&self, epoch: i64, id: &str) -> ResultRow<(AdmissionRecord, bool)> {
        self.run(true, Some(epoch), |tx| {
            let a = require(tx, id)?;
            if a.status != AdmissionStatus::Queued {
                return Err(fail("admission_started"));
            }
            tx.execute(
                "UPDATE session_admissions SET intent='redirect' WHERE admission_id=?",
                [id],
            )?;
            let q = rows(
                tx,
                "target_session_id=? AND status='queued' AND intent='redirect' ORDER BY seq",
                [&a.target_session_id],
            )?;
            let order = std::iter::once(id).chain(
                q.iter()
                    .map(|m| m.admission_id.as_str())
                    .filter(|v| *v != id),
            );
            for m in &q {
                tx.execute(
                    "UPDATE session_admissions SET seq=-seq WHERE admission_id=?",
                    [&m.admission_id],
                )?;
            }
            for (m, to) in q.iter().zip(order) {
                tx.execute(
                    "UPDATE session_admissions SET seq=? WHERE admission_id=?",
                    params![m.seq, to],
                )?;
            }
            Ok((
                require(tx, id)?,
                holds::resume_hold(tx, &a.target_session_id)?,
            ))
        })
    }
    fn mark_unknown(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        transfers: Option<SteerTransfers>,
    ) -> ResultRow<Transition> {
        self.run(true, Some(epoch), |tx| {
            owner::mark_unknown(tx, epoch, id, generation, transfers)
        })
    }
    fn rehome_queued(
        &self,
        epoch: i64,
        old: &str,
        new: &str,
        prefix: &str,
    ) -> ResultRow<Vec<String>> {
        self.run(true,Some(epoch),|tx|{
            for v in [old,new,prefix]{valid(v)?}
            session_generation(tx,new)?;
            if !rows(tx,"target_session_id=? AND status='unknown'",[old])?.is_empty(){return Ok(vec![])}
            let q=rows(tx,"target_session_id=? AND status='queued' AND instr(principal_id,?)=1 ORDER BY seq",[old,prefix])?;
            for a in &q{
                tx.execute("UPDATE session_admissions SET target_session_id=?,lineage_json=?,payload_digest=? WHERE admission_id=?",params![new,json!([new]).to_string(),digest(new,&a.payload,a.intent),a.admission_id])?;
            }
            if !q.is_empty(){
                let held=holds::held_requests(tx,old)?;
                holds::add_held(tx,new,q.iter().filter(|a|held.contains(&a.request_id)).map(|a|a.request_id.clone()))?;
                tx.execute("UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id IN (?,?)",[old,new])?;
            }
            Ok(q.into_iter().map(|a|a.admission_id).collect())
        })
    }
    fn retarget_local_automation(
        &self,
        epoch: i64,
        session: &str,
        principal: &str,
        old: &[String],
        new: &str,
    ) -> ResultRow<Vec<String>> {
        self.run(true,Some(epoch),|tx|{
            for v in [session,principal,new].into_iter().chain(old.iter().map(String::as_str)){valid(v)?}
            session_generation(tx,new)?;
            if !rows(tx,"target_session_id=? AND status='unknown'",[session])?.is_empty(){return Ok(vec![])}
            let mut changed=vec![];
            for mut a in rows(tx,"target_session_id=? AND status='queued' AND principal_id=? ORDER BY seq",[session,principal])?{
                if let Some(t)=a.payload.get_mut("local_automation_v1").and_then(|v|v.get_mut("target")){
                    if t.as_str().is_some_and(|s|old.iter().any(|v|v==s)){
                        *t=json!(new);
                        tx.execute("UPDATE session_admissions SET payload_json=?,payload_digest=? WHERE admission_id=?",params![serde_json::to_string(&a.payload)?,digest(session,&a.payload,a.intent),a.admission_id])?;
                        changed.push(a.admission_id);
                    }
                }
            }
            if !changed.is_empty(){tx.execute("UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id=?",[session])?;}
            Ok(changed)
        })
    }
    fn recover(&self, epoch: i64) -> ResultRow<usize> {
        self.run(true,Some(epoch),|tx|{
            tx.execute("UPDATE worker_executions SET status='unknown' WHERE status IN ('registered','running') AND owner_epoch<>?",[epoch])?;
            tx.execute("UPDATE session_admissions SET outcome='interrupted' WHERE status='terminal' AND outcome='steering' AND owner_epoch<>?",[epoch])?;
            let lost=rows(tx,"status='started' AND owner_epoch<>?",[epoch])?;
            let n=tx.execute("UPDATE session_admissions SET status='unknown' WHERE status='started' AND owner_epoch<>?",[epoch])?;
            for a in lost{sync_turn_clock(tx,&a.target_session_id)?;}
            Ok(n)
        })
    }
    fn resolve_unknown(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        notice: Option<&str>,
        captured: Option<CapturedResult>,
        owner_settle: bool,
    ) -> ResultRow<AdmissionRecord> {
        self.run(true, Some(epoch), |tx| {
            owner::resolve(tx, epoch, id, generation, notice, captured, owner_settle)
        })
    }
    fn record_wait(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        first: f64,
        deadline: f64,
    ) -> ResultRow<AdmissionWait> {
        self.run(true,Some(epoch),|tx|{
            let a=owner::current(tx,id,epoch,generation)?;
            let w=merged_wait(held_wait(tx,id)?.as_ref(),epoch,generation,first,deadline)?;
            put(tx,&wait_key(id),&json!({"epoch":epoch,"generation":generation,"reason":w.reason,"first_observed_at":w.first_observed_at,"deadline_at":w.deadline_at}))?;
            wait_view(id,Some(&w),a.status,a.owner_epoch,a.generation).ok_or_else(||fail("stale_generation"))
        })
    }
    fn clear_wait(&self, epoch: i64, id: &str, generation: i64) -> ResultRow<bool> {
        self.run(true, Some(epoch), |tx| {
            if held_wait(tx, id)?.is_some_and(|w| w.epoch == epoch && w.generation == generation) {
                drop_wait(tx, id)?;
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }
    fn compact_api_payloads(&self, ids: &[String]) -> ResultRow<usize> {
        self.run(true, None, |tx| {
            let mut n = 0;
            for id in ids {
                if let Some(a) =
                    rows(tx, &format!("({CANDIDATES}) AND admission_id=?"), [id])?.pop()
                {
                    if let Some(v) = crate::session_rules::api_payloads::compacted_api_payload(
                        &Value::Object(a.payload),
                        &a.request_id,
                    ) {
                        n += tx.execute(
                            "UPDATE session_admissions SET payload_json=? WHERE admission_id=?",
                            params![v.to_string(), id],
                        )?;
                    }
                }
            }
            Ok(n)
        })
    }
    fn unheld_media(
        &self,
        references: &[Object],
        after_id: i64,
        retain_history: bool,
        media_root: &str,
    ) -> ResultRow<UnheldMedia> {
        self.run(false,None,|tx|{
            let mut held=if retain_history{history(tx,references,after_id)?.1}else{HashSet::new()};
            let mut q=tx.prepare("SELECT payload_json,request_id FROM session_admissions WHERE status!='terminal' OR outcome='steering' OR json_type(payload_json,'$.api_turn_v1.media') IS NOT NULL")?;
            let mut c=q.query([])?;
            while let Some(row)=c.next()?{
                let payload:Value=serde_json::from_str(&row.get::<_,String>(0)?)?;
                let mut refs=crate::session_rules::media::admission_media_references(&payload);
                refs.extend(crate::session_rules::media::hosted_document_references(&row.get::<_,String>(1)?,&payload,std::path::Path::new(media_root)));
                refs.extend(payload["api_turn_v1"]["media"].as_array().into_iter().flatten().cloned());
                for item in refs{if let Some(p)=item["path"].as_str(){held.insert(p.to_owned());}}
            }
            let candidates=references.iter().filter(|r|r.get("path").and_then(Value::as_str).is_some_and(|p|!p.is_empty() && !held.contains(p))).cloned().collect();
            Ok(UnheldMedia{candidates,held})
        })
    }
    fn record_retired_media(&self, references: &[Object]) -> ResultRow<()> {
        self.run(true, None, |tx| {
            for r in references {
                let p = r
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| fail("invalid_params"))?;
                let key = format!("{}{:x}", media::PREFIX, Sha256::digest(p.as_bytes()));
                tx.execute(
                    "INSERT OR IGNORE INTO state_meta(key,value) VALUES(?,?)",
                    params![key, serde_json::to_string(r)?],
                )?;
            }
            Ok(())
        })
    }
    fn drop_retired_candidates(&self, keys: &[String]) -> ResultRow<()> {
        self.run(true, None, |tx| {
            for k in keys {
                if !k.starts_with(media::PREFIX) && !k.starts_with(media::SPILLOVER_PREFIX) {
                    return Err(fail("invalid_params"));
                }
                tx.execute("DELETE FROM state_meta WHERE key=?", [k])?;
            }
            Ok(())
        })
    }
    fn find(
        &self,
        principal: &str,
        session: &str,
        request: &str,
    ) -> ResultRow<Option<AdmissionRecord>> {
        self.run(false, None, |tx| {
            Ok(rows(
                tx,
                "principal_id=? AND target_session_id=? AND request_id=?",
                [principal, session, request],
            )?
            .pop())
        })
    }
    fn r#match(
        &self,
        request: Option<&str>,
        id: Option<&str>,
        principal: Option<&str>,
        session: Option<&str>,
        include_retired: bool,
    ) -> ResultRow<Vec<AdmissionRecord>> {
        self.run(false,None,|tx|{
            let mut all=rows(tx,"(?1 IS NULL OR request_id=?1) AND (?2 IS NULL OR admission_id=?2) AND (?3 IS NULL OR principal_id=?3) AND (?4 IS NULL OR target_session_id=?4) ORDER BY seq",params![request,id,principal,session])?;
            if let (true,Some(r))=(include_retired,request){
                let mut q=tx.prepare("SELECT json_extract(value,'$.admission_id') FROM state_meta WHERE key GLOB ? AND json_extract(value,'$.principal_id')='api' AND json_extract(value,'$.request_id')=?")?;
                for found in q.query_map(params![format!("{}*",terminal::ADMISSION_PREFIX),r],|row|row.get::<_,String>(0))?{
                    if let Some(a)=retired_by_id(tx,&found?)?{
                        if id.is_none_or(|i|a.admission_id==i) && session.is_none_or(|s|a.target_session_id==s) && principal.is_none_or(|p|a.principal_id==p){all.push(a)}
                    }
                }
            }
            Ok(all)
        })
    }
    fn list(&self, session: &str, pending_only: bool) -> ResultRow<Vec<AdmissionRecord>> {
        self.run(false, None, |tx| {
            rows(
                tx,
                "target_session_id=? AND (?=0 OR status<>'terminal') ORDER BY seq",
                params![session, pending_only],
            )
        })
    }
    fn get(&self, id: &str) -> ResultRow<Option<AdmissionRecord>> {
        self.run(false, None, |tx| {
            if let Some(a) = get(tx, id)? {
                Ok(Some(a))
            } else {
                retired_by_id(tx, id)
            }
        })
    }
    fn queue_hold(&self, session: &str) -> ResultRow<HashSet<String>> {
        self.run(false, None, |tx| {
            Ok(holds::held_requests(tx, session)?.into_iter().collect())
        })
    }
    fn steer_evidence(&self, id: &str) -> ResultRow<Option<SteerEvidence>> {
        self.run(false, None, |tx| {
            let Some(raw) = meta(tx, &terminal::steer_evidence_key(id))? else {
                return Ok(None);
            };
            Ok(Some(match serde_json::from_str::<String>(&raw)?.as_str() {
                "consumed" => SteerEvidence::Consumed,
                "needs_confirmation" => SteerEvidence::NeedsConfirmation,
                _ => SteerEvidence::Unknown,
            }))
        })
    }
    fn latest_admission(
        &self,
        session: &str,
        marker: &str,
        accept: AcceptPayload<'_>,
    ) -> ResultRow<Option<AdmissionRecord>> {
        self.run(false, None, |tx| {
            let mut q = tx.prepare(
                "SELECT * FROM session_admissions WHERE target_session_id=? ORDER BY seq DESC",
            )?;
            for r in q.query_map([session], row)? {
                let a = r?;
                if a.payload.contains_key(marker) && accept.map(|f| f(&a.payload)).unwrap_or(true) {
                    return Ok(Some(a));
                }
            }
            Ok(None)
        })
    }
    fn admitting(&self, session: &str, identity: &str) -> ResultRow<Option<AdmissionRecord>> {
        self.run(false, None, |tx| {
            Ok(rows(
                tx,
                "target_session_id=? AND principal_id GLOB 'automation:*' ORDER BY seq",
                [session],
            )?
            .into_iter()
            .find(|a| {
                crate::session_rules::automation::admits_identity(&json!(a.payload), identity)
            }))
        })
    }
    fn settled_result(
        &self,
        id: &str,
        epoch: Option<i64>,
        generation: Option<i64>,
    ) -> ResultRow<Option<AdmissionResult>> {
        self.run(false, epoch, |tx| {
            if epoch.is_some() != generation.is_some() {
                return Err(fail("invalid_params"));
            }
            let record = require(tx, id)?;
            if epoch.is_some() && (record.owner_epoch != epoch || record.generation != generation) {
                return Err(fail("stale_generation"));
            }
            if record.status != AdmissionStatus::Terminal {
                return Ok(epoch.map(|_| AdmissionResult {
                    record,
                    result: None,
                }));
            }
            let Some(raw) = meta(tx, &format!("{}{id}", terminal::RESULT_PREFIX))? else {
                if epoch.is_some() {
                    return Err(fail("storage_unavailable"));
                }
                return Ok(None);
            };
            let result = Some(serde_json::from_value(terminal::load_result(&raw)?)?);
            Ok(Some(AdmissionResult { record, result }))
        })
    }
    fn wait(&self, id: &str) -> ResultRow<Option<AdmissionWait>> {
        self.run(false, None, |tx| {
            let Some(a) = get(tx, id)? else {
                return Ok(None);
            };
            Ok(wait_view(
                id,
                held_wait(tx, id)?.as_ref(),
                a.status,
                a.owner_epoch,
                a.generation,
            ))
        })
    }
    fn retired_replay(
        &self,
        epoch: i64,
        principal: &str,
        session: &str,
        request: &str,
        payload: &Object,
        intent: AdmissionIntent,
    ) -> ResultRow<Option<AdmissionRecord>> {
        self.run(false, Some(epoch), |tx| {
            for v in [principal, session, request] {
                valid(v)?
            }
            replay(
                tx,
                principal,
                session,
                request,
                &digest(session, payload, intent),
            )
        })
    }
    fn pending_targets(
        &self,
        statuses: &HashSet<String>,
        principal: Option<&str>,
    ) -> ResultRow<HashSet<String>> {
        self.run(false,None,|tx|{
            let mut q=tx.prepare("SELECT DISTINCT target_session_id FROM session_admissions WHERE status IN (SELECT value FROM json_each(?1)) AND (?2 IS NULL OR principal_id=?2)")?;
            let ids=q.query_map(params![serde_json::to_string(statuses)?,principal],|r|r.get(0))?.collect::<rusqlite::Result<HashSet<String>>>()?;
            Ok(ids)
        })
    }
    fn list_unknown(&self) -> ResultRow<Vec<AdmissionRecord>> {
        self.run(false, None, |tx| {
            rows(tx, "status='unknown' ORDER BY seq", [])
        })
    }
    fn has_pending(
        &self,
        sessions: &[String],
        statuses: Option<&HashSet<String>>,
    ) -> ResultRow<bool> {
        self.run(false,None,|tx|{
            Ok(tx.query_row("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE (?1 OR target_session_id IN (SELECT value FROM json_each(?2))) AND (?3 OR status IN (SELECT value FROM json_each(?4))))",params![sessions.is_empty(),serde_json::to_string(sessions)?,statuses.is_none(),serde_json::to_string(&statuses)?],|r|r.get(0))?)
        })
    }
    fn ledger_busy(&self, session: &str, target: &str) -> ResultRow<bool> {
        self.run(false,None,|tx|{
            Ok(tx.query_row("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id=? AND status<>'terminal' UNION ALL SELECT 1 FROM worker_executions WHERE session_id IN (?,?) AND status<>'terminal')",[session,session,target],|r|r.get(0))?)
        })
    }
    fn webhook_ingress_payloads(&self, chat_id: &str) -> ResultRow<Vec<Object>> {
        self.run(false,None,|tx|{
            Ok(rows(tx,"json_extract(payload_json,'$.native_text_v1.source.chat_id')=? AND json_extract(payload_json,'$.native_text_v1.source.platform')='webhook' AND json_extract(payload_json,'$.native_text_v1.automation') IS NULL",[chat_id])?.into_iter().map(|a|a.payload).collect())
        })
    }
    fn unfinalized_webhook_admissions(&self) -> ResultRow<Vec<String>> {
        self.run(false,None,|tx|{
            Ok(rows(tx,"target_session_id IN (SELECT id FROM sessions WHERE source='webhook' AND ended_at IS NULL) AND status='terminal' AND generation IS NOT NULL AND json_extract(payload_json,'$.native_text_v1.source.platform')='webhook' AND json_extract(payload_json,'$.native_text_v1.automation') IS NULL",[])?.into_iter().map(|a|a.admission_id).collect())
        })
    }
    fn terminal_ids(&self, ids: &[String]) -> ResultRow<HashSet<String>> {
        self.run(false,None,|tx|{
            let mut q=tx.prepare("SELECT admission_id FROM session_admissions WHERE status='terminal' AND admission_id IN (SELECT value FROM json_each(?))")?;
            let result=q.query_map([serde_json::to_string(ids)?],|r|r.get(0))?.collect::<rusqlite::Result<HashSet<String>>>()?;
            Ok(result)
        })
    }
    fn api_compaction_candidates(&self) -> ResultRow<Vec<String>> {
        self.run(false, None, |tx| {
            let mut q = tx.prepare(&format!(
                "SELECT admission_id FROM session_admissions WHERE {CANDIDATES}"
            ))?;
            let result = q
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(result)
        })
    }
    fn history_mentions(&self, references: &[Object]) -> ResultRow<(i64, HashSet<String>)> {
        self.run(false, None, |tx| history(tx, references, 0))
    }
    fn settled_media(&self) -> ResultRow<Vec<Vec<Object>>> {
        self.run(false,None,|tx|{
            let mut result=Vec::new();
            let mut q=tx.prepare("SELECT payload_json FROM session_admissions WHERE status='terminal' AND COALESCE(outcome,'')<>'steering' ORDER BY seq")?;
            let mut c=q.query([])?;
            while let Some(row)=c.next()?{
                let payload:Value=serde_json::from_str(&row.get::<_,String>(0)?)?;
                let refs:Vec<Object>=crate::session_rules::media::admission_media_references(&payload).into_iter().filter_map(|v|v.as_object().cloned()).collect();
                if !refs.is_empty(){result.push(refs)}
            }
            Ok(result)
        })
    }
    fn retired_candidates(&self, kind: RetiredKind) -> ResultRow<Vec<(String, Value)>> {
        self.run(false, None, |tx| {
            let prefix = match kind {
                RetiredKind::Media => media::PREFIX,
                RetiredKind::Spillover => media::SPILLOVER_PREFIX,
            };
            let mut q =
                tx.prepare("SELECT key,value FROM state_meta WHERE key GLOB ? ORDER BY key")?;
            let mut c = q.query([format!("{prefix}*")])?;
            let mut result = vec![];
            while let Some(row) = c.next()? {
                result.push((
                    row.get(0)?,
                    serde_json::from_str(&row.get::<_, String>(1)?)?,
                ));
            }
            Ok(result)
        })
    }
}
