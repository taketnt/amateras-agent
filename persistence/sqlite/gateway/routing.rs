use super::{_local_lineage as handoff, _routes as routes};
use crate::{
    cron::jobs_time::now_epoch,
    persistence::{
        conversation::sessions::{SessionLineageKind, SessionRecord, TitleSource},
        core::{artifacts::SessionArtifacts, errors::PersistenceError, identity::SessionId},
        gateway::routing::*,
        sqlite::conversation::_store::{
            sessions::{get_session, parse_model_config},
            sql_common::{ensure_store_schema, resume_lineage_ids, sql_session_last_active},
        },
    },
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Mutex,
};

pub fn ensure_routing_schema(db: &Connection) -> rusqlite::Result<()> {
    ensure_store_schema(db)?;
    for col in ["transport_profile", "handoff_state"] {
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name=?)",
            [col],
            |r| r.get::<_, bool>(0),
        )? {
            db.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {col} TEXT"))?;
        }
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS gateway_routing(scope TEXT NOT NULL DEFAULT '',session_key TEXT NOT NULL,
        entry_json TEXT NOT NULL,updated_at REAL NOT NULL,PRIMARY KEY(scope,session_key));
        CREATE INDEX IF NOT EXISTS idx_session_keys ON sessions(session_key,source);")
}
pub(super) fn err(e: rusqlite::Error) -> PersistenceError {
    PersistenceError::PermanentStoreError(e.to_string())
}
fn record(v: &Value) -> SessionRecord {
    let string = |k: &str| v[k].as_str().map(str::to_owned);
    let integer = |k: &str| v[k].as_i64().unwrap_or_default();
    let cfg = parse_model_config(&v["model_config"]);
    let kind = if !cfg["_reset_from"].is_null() {
        SessionLineageKind::Reset
    } else if !cfg["_branched_from"].is_null() {
        SessionLineageKind::Branch
    } else if !cfg["_delegate_from"].is_null() {
        SessionLineageKind::Delegate
    } else {
        SessionLineageKind::None
    };
    SessionRecord {
        session_id: SessionId(string("id").unwrap_or_default()),
        source: string("source").unwrap_or_default(),
        created_source: string("created_source"),
        user_id: string("user_id"),
        session_key: string("session_key"),
        chat_id: string("chat_id"),
        chat_type: string("chat_type"),
        thread_id: string("thread_id"),
        display_name: string("display_name"),
        origin: string("origin_json").and_then(|s| serde_json::from_str(&s).ok()),
        expiry_finalized: integer("expiry_finalized") != 0 || v["expiry_finalized"] == true,
        model: string("model"),
        model_config: cfg
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        system_prompt: string("system_prompt"),
        system_prompt_hash: string("system_prompt_hash"),
        parent_session_id: string("parent_session_id").map(SessionId),
        lineage_kind: kind,
        reset_from: string("_reset_from").map(SessionId),
        branched_from: string("_branched_from").map(SessionId),
        started_at: v["started_at"].as_f64().unwrap_or_default(),
        ended_at: v["ended_at"].as_f64(),
        end_reason: string("end_reason"),
        message_count: integer("row_count"),
        tool_call_count: integer("tool_call_count"),
        input_tokens: integer("input_tokens"),
        output_tokens: integer("output_tokens"),
        cache_read_tokens: integer("cache_read_tokens"),
        cache_write_tokens: integer("cache_write_tokens"),
        reasoning_tokens: integer("reasoning_tokens"),
        api_call_count: integer("api_call_count"),
        cwd: string("cwd"),
        git_branch: string("git_branch"),
        git_repo_root: string("git_repo_root"),
        git_metadata_generation: integer("git_metadata_generation"),
        title: string("title"),
        title_source: match v["title_source"].as_str() {
            Some("llm") => Some(TitleSource::Llm),
            Some("derived") => Some(TitleSource::Derived),
            Some("user") => Some(TitleSource::User),
            _ => None,
        },
        last_activity_at: v["last_activity_at"].as_f64(),
        last_activity_description: string("last_activity_description"),
        last_activity_provenance: string("last_activity_provenance"),
        handoff_state: string("handoff_state"),
        handoff_platform: string("handoff_platform"),
        handoff_error: string("handoff_error"),
        compression_failure_cooldown_until: v["compression_failure_cooldown_until"].as_f64(),
        compression_failure_error: string("compression_failure_error"),
        compression_fallback_streak: integer("compression_fallback_streak"),
        compression_ineffective_count: integer("compression_ineffective_count"),
        compression_recovery_deadline: v["compression_recovery_deadline"].as_f64(),
        compression_overload_streak: integer("compression_overload_streak"),
        profile_name: string("profile_name"),
        transport_profile: string("transport_profile"),
        rewind_count: integer("rewind_count"),
        archived: integer("archived") != 0 || v["archived"] == true,
        auto_archived: integer("archived") == 2,
        pinned: integer("pinned") != 0 || v["pinned"] == true,
        hidden: integer("hidden") != 0 || v["hidden"] == true,
        last_read_at: v["last_read_at"].as_f64(),
        tool_pin: string("tool_names").and_then(|s| serde_json::from_str(&s).ok()),
        transcript_revision: integer("revision"),
        runtime_revision: integer("runtime_revision"),
        runtime_generation: integer("runtime_generation"),
        lineage_origin_id: string("lineage_origin_id").map(SessionId),
        model_config_corrupt: v["model_config"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && serde_json::from_str::<Object>(s).is_err()),
        model_config_json: string("model_config"),
        origin_json: string("origin_json"),
        tool_names: string("tool_names"),
        prompt_cache_clock: string("prompt_cache_clock"),
        project_id: string("project_id"),
        fork_after_row_id: v["fork_after_row_id"].as_i64(),
        turn_started_at: v["turn_started_at"].as_f64(),
    }
}
pub struct SQLiteRoutingRepository {
    db: Mutex<Connection>,
    profile: String,
}
impl SQLiteRoutingRepository {
    pub fn new(db: Connection, profile: String) -> RoutingResult<Self> {
        ensure_routing_schema(&db).map_err(err)?;
        Ok(Self {
            db: Mutex::new(db),
            profile,
        })
    }
    fn with<T>(
        &self,
        write: bool,
        f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> RoutingResult<T> {
        let mut db = self
            .db
            .lock()
            .map_err(|_| PersistenceError::StoreUnavailable("routing lock poisoned".into()))?;
        let tx = db
            .transaction_with_behavior(if write {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            })
            .map_err(err)?;
        let result = f(&tx).map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(result)
    }
}
// Keep sidebar and recovery selection identical, including reset barriers.
const PEER_QUERY: &str = "SELECT s.id,(s.row_count>0 OR EXISTS(SELECT 1 FROM messages WHERE session_id=s.id)) AS populated
                    FROM sessions s WHERE s.source=?1 AND (s.ended_at IS NULL OR s.end_reason IN
                    ('agent_close','ws_orphan_reap','superseded_by_resume','startup_orphan_reap') OR s.handoff_state='completed')
                    AND CASE WHEN json_valid(s.model_config) THEN json_extract(s.model_config,'$._delegate_from') IS NULL ELSE 1 END
                    AND CASE WHEN ?2 THEN s.session_key=?3 ELSE populated AND COALESCE(s.profile_name,?8)=?8 AND
                        COALESCE(s.user_id,'')=COALESCE(?4,'') AND COALESCE(s.chat_id,'')=COALESCE(?5,'')
                        AND COALESCE(s.chat_type,'')=COALESCE(?6,'') AND COALESCE(s.thread_id,'')=COALESCE(?7,'') END
                    AND NOT EXISTS(SELECT 1 FROM sessions b WHERE b.source=s.source AND
                        CASE WHEN ?2 THEN b.session_key=s.session_key ELSE COALESCE(b.user_id,'')=COALESCE(s.user_id,'')
                        AND COALESCE(b.chat_id,'')=COALESCE(s.chat_id,'') AND COALESCE(b.chat_type,'')=COALESCE(s.chat_type,'')
                        AND COALESCE(b.thread_id,'')=COALESCE(s.thread_id,'') AND COALESCE(b.profile_name,?8)=?8 END
                        AND b.end_reason IN ('session_reset','session_switch','idle','daily','suspended','resume_pending_expired')
                        AND b.ended_at>COALESCE(s.last_activity_at,s.started_at))
                    ORDER BY populated DESC,COALESCE(s.last_activity_at,s.started_at) DESC LIMIT 1";

/// Key-only branch of latest_session_for_peer for a caller's read snapshot.
/// This avoids decoding the conversation body or acquiring a second connection.
pub(crate) fn latest_route_id(
    db: &Connection,
    profile: &str,
    source: &str,
    key: &str,
) -> rusqlite::Result<Option<String>> {
    if key.is_empty() {
        return Ok(None);
    }
    db.prepare_cached(PEER_QUERY)?
        .query_row(
            params![
                source,
                true,
                key,
                rusqlite::types::Null,
                rusqlite::types::Null,
                rusqlite::types::Null,
                rusqlite::types::Null,
                profile
            ],
            |row| row.get(0),
        )
        .optional()
}

impl RoutingRepository for SQLiteRoutingRepository {
    fn upsert_routing_entry(&self, key: &str, entry: &str, scope: &str) -> RoutingResult<()> {
        self.with(true, |tx| {
            routes::upsert(tx, scope, key, entry, now_epoch()).map(|_| ())
        })
    }
    fn replace_routing_entries(
        &self,
        entries: &BTreeMap<String, String>,
        scope: &str,
    ) -> RoutingResult<BTreeSet<String>> {
        self.with(true,|tx|{
            let mut skipped=BTreeSet::new();
            let mut keep=Vec::new();
            let now=now_epoch();
            for (key,entry) in entries {
                if key.is_empty() || entry.is_empty(){continue;}
                if routes::upsert(tx,scope,key,entry,now)? {keep.push(key);} else {skipped.insert(key.clone());}
            }
            tx.execute("DELETE FROM gateway_routing WHERE scope=? AND session_key NOT IN (SELECT value FROM json_each(?))",
                params![scope,json!(keep).to_string()])?;
            Ok(skipped)
        })
    }
    fn fence_retired_routes(
        &self,
        ids: &[String],
        ns: &str,
        expiring: &[String],
    ) -> RoutingResult<()> {
        self.with(true, |tx| {
            routes::fence_shared_routes(tx, ns, ids, expiring, now_epoch())
        })
    }
    fn record_session_peer(&self, p: RecordSessionPeerRequest<'_>) -> RoutingResult<()> {
        if p.session_id.is_empty() || p.session_key.is_none_or(str::is_empty) {
            return Ok(());
        }
        self.with(true,|tx|{
            let ids=if p.include_compression_ancestors {resume_lineage_ids(tx,p.session_id)?} else {
                tx.execute(r#"INSERT INTO sessions(id,revision,phase,row_count,todos,source,created_source,profile_name,started_at)
                    VALUES(?1,0,'new',0,'{"revision":0,"todos":[]}',?2,?2,?3,?4) ON CONFLICT(id) DO NOTHING"#,
                    params![p.session_id,p.source,self.profile,now_epoch()])?;
                vec![p.session_id.to_owned()]
            };
            for id in &ids {
                tx.execute("UPDATE sessions SET session_key=?,source=?,user_id=?,chat_id=?,chat_type=?,thread_id=?,
                    display_name=COALESCE(?,display_name),origin_json=COALESCE(?,origin_json),
                    transport_profile=COALESCE(?,transport_profile) WHERE id=?",
                    params![p.session_key,p.source,p.user_id,p.chat_id,p.chat_type,p.thread_id,p.display_name,p.origin_json,p.transport_profile,id])?;
            }
            if p.messaging_lane {
                let moved=handoff::moved_receipts(tx,Some(&ids))?;
                handoff::hand_off_conversations(tx,&moved)?;
            }
            Ok(())
        })
    }
    fn sweep_routing_entries_for_sessions(&self, ids: &[String]) -> RoutingResult<i64> {
        let ids: HashSet<_> = ids.iter().map(String::as_str).collect();
        self.with(true, |tx| routes::sweep(tx, |_, id| ids.contains(id)))
    }
    fn route_retired(&self, key: &str, entry: &str) -> RoutingResult<bool> {
        self.with(false, |tx| {
            routes::route_retired(tx, key, entry, now_epoch())
        })
    }
    fn load_routing_entries(&self, scope: &str) -> RoutingResult<BTreeMap<String, String>> {
        self.with(false, |tx| {
            let mut stmt =
                tx.prepare("SELECT session_key,entry_json FROM gateway_routing WHERE scope=?")?;
            let rows = stmt.query_map([scope], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect()
        })
    }
    fn routing_entry_for_session(&self, id: &str) -> RoutingResult<Option<Object>> {
        self.with(false,|tx|{
            let raw:Option<String>=tx.query_row("SELECT entry_json FROM gateway_routing WHERE
                CASE WHEN json_valid(entry_json) THEN json_extract(entry_json,'$.session_id')=? END LIMIT 1",[id],|r|r.get(0)).optional()?;
            Ok(raw.and_then(|s|serde_json::from_str(&s).ok()))
        })
    }
    fn latest_session_for_peer(
        &self,
        source: &str,
        user: Option<&str>,
        key: Option<&str>,
        chat: Option<&str>,
        kind: Option<&str>,
        thread: Option<&str>,
    ) -> RoutingResult<Option<RecoveredPeerSession>> {
        let Some(key) = key.filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        self.with(false, |tx| {
            for by_key in [true, false] {
                if !by_key && (chat.is_none() || kind.is_none()) {
                    break;
                }
                let row: Option<(String, bool)> = tx
                    .query_row(
                        PEER_QUERY,
                        params![source, by_key, key, user, chat, kind, thread, self.profile],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((id, has_messages)) = row {
                    return Ok(get_session(tx, &id)?.map(|v| RecoveredPeerSession {
                        session: record(&v),
                        has_messages,
                    }));
                }
            }
            Ok(None)
        })
    }
    fn session_for_origin(
        &self,
        platform: &str,
        chat: &str,
        thread: Option<&str>,
        user: Option<&str>,
    ) -> RoutingResult<Option<String>> {
        if platform.is_empty() || chat.is_empty() {
            return Ok(None);
        }
        self.with(false,|tx|{
            let mut q=tx.prepare("SELECT id,COALESCE(user_id,'') FROM sessions WHERE source=?1 COLLATE NOCASE AND session_key IS NOT NULL
                AND chat_id=?2 AND ended_at IS NULL AND (?3 IS NULL OR COALESCE(thread_id,'')=?3) ORDER BY started_at DESC")?;
            let rows=q.query_map(params![platform,chat,thread],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            if let Some(uid)=user.filter(|s|!s.is_empty()){
                if let Some((id,_))=rows.iter().find(|(_,u)|u==uid){return Ok(Some(id.clone()));}
                if rows.len()>1 {return Ok(None);}
            } else if rows.iter().map(|(_,u)|u.trim()).filter(|s|!s.is_empty()).collect::<HashSet<_>>().len()>1 {return Ok(None);}
            Ok(rows.into_iter().next().map(|r|r.0))
        })
    }
    fn adopt_orphan(&self, orphan: &str, donor: &str) -> RoutingResult<bool> {
        if orphan.is_empty() || donor.is_empty() || orphan == donor {
            return Ok(false);
        }
        self.with(true,|tx|{
            let changed=tx.execute("UPDATE sessions AS o SET (session_key,chat_id,chat_type,thread_id,user_id,origin_json,display_name,parent_session_id)=
                (SELECT d.session_key,COALESCE(o.chat_id,d.chat_id),COALESCE(o.chat_type,d.chat_type),COALESCE(o.thread_id,d.thread_id),
                COALESCE(o.user_id,d.user_id),COALESCE(o.origin_json,d.origin_json),COALESCE(o.display_name,d.display_name),
                COALESCE(o.parent_session_id,d.id) FROM sessions d WHERE d.id=?1) WHERE o.id=?2 AND o.session_key IS NULL
                AND EXISTS(SELECT 1 FROM sessions d WHERE d.id=?1 AND COALESCE(d.session_key,'')!='' AND d.source IS o.source
                AND COALESCE(d.profile_name,?3)=COALESCE(o.profile_name,?3) AND (o.user_id IS NULL OR d.user_id IS NULL OR o.user_id=d.user_id))",
                params![donor,orphan,self.profile])?;
            if changed!=1 {return Ok(false);}
            tx.execute("UPDATE sessions SET ended_at=COALESCE(ended_at,?),end_reason=? WHERE id=?",
                params![now_epoch(),END_REASON_SUPERSEDED_BY_REPAIR,donor])?;
            Ok(true)
        })
    }
    fn orphaned_sessions(&self, max_gap: Option<f64>) -> RoutingResult<Vec<OrphanReport>> {
        self.with(false,|tx|{
            let gap=max_gap.unwrap_or(ORPHAN_ADOPTION_MAX_GAP_S);
            let mut q=tx.prepare(&format!("SELECT o.id,o.source,o.started_at,{},o.parent_session_id,o.user_id,o.profile_name,
                (SELECT COUNT(*) FROM messages WHERE session_id=o.id) AS n FROM sessions o WHERE o.session_key IS NULL AND n>0
                AND COALESCE(o.source,'')!='tool' AND CASE WHEN json_valid(o.model_config) THEN
                json_extract(o.model_config,'$._branched_from') IS NULL AND json_extract(o.model_config,'$._delegate_from') IS NULL
                ELSE o.model_config IS NULL END ORDER BY o.started_at",sql_session_last_active("o")))?;
            let mut rows=q.query([])?;
            let mut reports=Vec::new();
            let mut seen=BTreeMap::<String,usize>::new();
            let mut donor=tx.prepare(&format!("SELECT d.id,d.session_key,{} AS activity FROM sessions d
                WHERE d.session_key IS NOT NULL AND d.source IS ?1 AND COALESCE(d.profile_name,?2)=COALESCE(?3,?2)
                AND CASE WHEN ?4 IS NOT NULL THEN d.id=?4 ELSE (COALESCE(d.user_id,'')='' OR COALESCE(?5,'')='' OR d.user_id=?5)
                AND activity BETWEEN ?6 AND ?7 AND activity<?8 END LIMIT 2",sql_session_last_active("d")))?;
            while let Some(o)=rows.next()? {
                let source:Option<String>=o.get(1)?;
                let started_at:Option<f64>=o.get(2)?;
                let last_active:Option<f64>=o.get(3)?;
                let parent:Option<String>=o.get(4)?;
                let t=started_at.unwrap_or_default();
                let matches=donor.query_map(params![source,self.profile,o.get::<_,Option<String>>(6)?,parent,o.get::<_,Option<String>>(5)?,t-gap,t+gap,last_active],
                    |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
                let (donor_id,session_key,evidence,reason)=if matches.len()==1 {
                    let (id,key)=matches[0].clone();
                    *seen.entry(id.clone()).or_default()+=1;
                    (Some(SessionId(id)),Some(key),if parent.is_some(){"lineage"}else{"contiguity"},"")
                } else {(None,None,"",if matches.is_empty(){"no eligible predecessor"}else{"ambiguous predecessors"})};
                reports.push(OrphanReport{orphan_id:SessionId(o.get(0)?),source,message_count:o.get(7)?,started_at,last_active,
                    adoptable:donor_id.is_some(),donor_id,session_key,evidence:evidence.into(),reason:reason.into()});
            }
            for r in &mut reports {
                if r.donor_id.as_ref().is_some_and(|id|seen[&id.0]>1) {r.adoptable=false;r.reason="multiple sessions claim this predecessor".into();}
            }
            Ok(reports)
        })
    }
    fn never_active_keyed_sessions(&self, days: f64) -> RoutingResult<Vec<NeverActiveSession>> {
        if !days.is_finite() || days < 0. {
            return Err(err(rusqlite::Error::InvalidQuery));
        }
        self.with(false,|tx|{
            let mut q=tx.prepare("SELECT id,session_key,source,chat_id,chat_type,user_id,started_at FROM sessions s
                WHERE session_key IS NOT NULL AND ended_at IS NULL AND title IS NULL AND last_activity_at IS NULL AND last_active IS NULL
                AND row_count=0 AND pinned=0 AND archived=0 AND started_at<? AND NOT EXISTS(SELECT 1 FROM messages m WHERE m.session_id=s.id)
                ORDER BY started_at")?;
            let rows=q.query_map([now_epoch()-days*86400.],|r|Ok(NeverActiveSession{session_id:SessionId(r.get(0)?),session_key:r.get(1)?,
                source:r.get(2)?,chat_id:r.get(3)?,chat_type:r.get(4)?,user_id:r.get(5)?,started_at:r.get(6)?}))?;
            rows.collect()
        })
    }
    fn prune_never_active(
        &self,
        days: f64,
        _artifacts: Option<&SessionArtifacts>,
        _media_root: &str,
    ) -> RoutingResult<NeverActivePrune> {
        let rows = self.never_active_keyed_sessions(days)?;
        if !rows.is_empty() {
            return Err(PersistenceError::CapabilityUnsupported(
                "guarded session deletion".into(),
            ));
        }
        Ok(NeverActivePrune {
            sessions_deleted: 0,
            routing_entries_deleted: 0,
            sessions_skipped: 0,
            deleted_ids: vec![],
            removed_ids: vec![],
        })
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        session_id,
    }
}

pub const SAVE_BATCH: usize = 5_000;

crate::native::inputs::required! {
    Donor {
        chat_id,
        chat_type,
        display_name,
        origin_json,
        profile_name,
        session_key,
        source,
        thread_id,
        user_id,
    }
    Entry {
        session_id,
    }
    Orphan {
        id,
        last_active,
        parent_session_id,
        profile_name,
        session_key,
        source,
        started_at,
        user_id,
    }
    Record {
        donor_id,
    }
    Row {
        entry_json,
        scope,
        session_key,
    }
}

crate::native::inputs::assign! {
    Record {
        set_adoptable ["adoptable"] => false,
        set_reason ["reason"],
    }
}
