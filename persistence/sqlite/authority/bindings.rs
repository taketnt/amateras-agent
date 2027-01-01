//! Session bindings share one connection, one profile, and an externally issued runtime epoch.
use super::{
    _binding_api as api, _binding_history as history, _local as policy,
    _local_migration as migration,
};
use crate::persistence::{
    authority::{admissions::AdmissionGate, bindings::*, vocabulary::OwnerRule},
    core::{
        errors::{AuthorityRefusal, PersistenceError},
        fences::AuthorityEpoch,
        identity::SessionId,
    },
    sqlite::conversation::_store::{local, local_lineage, model_config, sql_common},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};

pub fn ensure_binding_schema(db: &Connection) -> rusqlite::Result<()> {
    sql_common::ensure_store_schema(db)?;
    crate::persistence::sqlite::workers::executions::ensure_worker_schema(db)?;
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name='project_id')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        db.execute_batch("ALTER TABLE sessions ADD COLUMN project_id TEXT")?;
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS gateway_routing(scope TEXT NOT NULL DEFAULT '',session_key TEXT NOT NULL,
        entry_json TEXT NOT NULL,updated_at REAL NOT NULL,PRIMARY KEY(scope,session_key));")?;
    super::subagents::ensure_subagent_indexes(db)
}

pub(super) fn refusal(reason: &str) -> PersistenceError {
    AuthorityRefusal::new(reason).into()
}
pub(super) fn sql(e: rusqlite::Error) -> PersistenceError {
    PersistenceError::PermanentStoreError(e.to_string())
}
pub(super) fn meta(db: &Connection, key: &str) -> BindingResult<Option<String>> {
    db.query_row("SELECT value FROM state_meta WHERE key=?", [key], |r| {
        r.get(0)
    })
    .optional()
    .map_err(sql)
}
pub(super) fn decode(s: &str) -> BindingResult<Value> {
    serde_json::from_str(s).map_err(|_| refusal("storage_unavailable"))
}
pub(super) fn text<'a>(v: &'a Value, k: &str) -> BindingResult<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| refusal("storage_unavailable"))
}

pub struct SQLiteSessionBindingRepository {
    db: Mutex<Connection>,
    profile: String,
}
impl SQLiteSessionBindingRepository {
    pub fn new(db: Connection, profile: String) -> BindingResult<Self> {
        if profile.trim().is_empty() {
            return Err(refusal("invalid_params"));
        }
        ensure_binding_schema(&db).map_err(sql)?;
        Ok(Self {
            db: Mutex::new(db),
            profile,
        })
    }
    fn read<T>(&self, f: impl FnOnce(&Connection) -> BindingResult<T>) -> BindingResult<T> {
        let mut db = self.db.lock().map_err(|_| refusal("storage_unavailable"))?;
        let tx = db.transaction().map_err(sql)?;
        let value = f(&tx)?;
        tx.rollback().map_err(sql)?;
        Ok(value)
    }
    fn write<T>(
        &self,
        epoch: AuthorityEpoch,
        f: impl FnOnce(&Transaction<'_>) -> BindingResult<T>,
    ) -> BindingResult<T> {
        let mut db = self.db.lock().map_err(|_| refusal("storage_unavailable"))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let live: Option<u64> = tx
            .query_row(
                "SELECT epoch FROM runtime_epoch WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        if live != Some(epoch.value()) || epoch.value() == 0 {
            return Err(refusal("stale_epoch"));
        }
        let value = f(&tx)?;
        tx.commit().map_err(sql)?;
        Ok(value)
    }
}
impl SessionBindingRepository for SQLiteSessionBindingRepository {
    fn reserve(
        &self,
        epoch: AuthorityEpoch,
        b: &NewSessionBinding,
        request: Option<&Object>,
        owner: Option<&OwnerRule>,
    ) -> BindingResult<ReservedBinding> {
        if b.profile_id != self.profile {
            return Err(refusal("permission_denied"));
        }
        self.write(epoch, |tx| policy::reserve(tx, b, request, owner))
    }
    fn adopt_untracked_compression(
        &self,
        epoch: AuthorityEpoch,
        id: &SessionId,
        expected: &SessionBinding,
    ) -> BindingResult<()> {
        self.write(epoch, |tx| {
            let old = policy::receipt(tx, &id.0)?;
            if old != *expected {
                return Ok(());
            }
            let new = policy::restorable(tx, &old)?;
            if old != new {
                policy::publish(tx, &old, &new)?;
            }
            Ok(())
        })
    }
    fn reset_target(
        &self,
        epoch: AuthorityEpoch,
        parent: &SessionId,
        entry: &Object,
    ) -> BindingResult<()> {
        self.write(epoch, |tx| {
            let owner = local::local_lineage_owner(tx, &parent.0).map_err(sql)?;
            if policy::receipt(tx, &owner)?.profile_id != self.profile {
                return Err(refusal("permission_denied"));
            }
            policy::reset_target(tx, &parent.0, entry)
        })
    }
    fn end_idle(
        &self,
        epoch: AuthorityEpoch,
        id: &SessionId,
        target: &SessionId,
        reason: &str,
    ) -> BindingResult<usize> {
        self.write(epoch, |tx| policy::end_idle(tx, &id.0, &target.0, reason))
    }
    fn bind_api(
        &self,
        epoch: AuthorityEpoch,
        b: &NewApiBinding,
        gate: AdmissionGate<'_>,
        walked: Option<&SessionId>,
    ) -> BindingResult<()> {
        self.write(epoch, |tx| {
            api::bind_api(tx, b, gate, walked, &self.profile)
        })
    }
    fn release_handed_off_receipts(
        &self,
        epoch: AuthorityEpoch,
        lanes: &HashSet<String>,
    ) -> BindingResult<HashMap<String, (String, String)>> {
        self.write(epoch, |tx| policy::release_handed_off_receipts(tx, lanes))
    }
    fn target_has_history(&self, id: &str) -> BindingResult<bool> {
        self.read(|db|db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?1 UNION ALL
            SELECT 1 FROM session_admissions WHERE target_session_id=?1 UNION ALL SELECT 1 FROM worker_executions
            WHERE session_id=?1 UNION ALL SELECT 1 FROM sessions WHERE parent_session_id=?1)",[id],|r|r.get(0)).map_err(sql))
    }
    fn receipt(&self, id: &SessionId) -> BindingResult<SessionBinding> {
        self.read(|db| policy::receipt(db, &id.0))
    }
    fn local_session_ids(&self) -> BindingResult<Vec<SessionId>> {
        self.read(|db| policy::local_ids(db, false))
    }
    fn acp_session_ids(&self) -> BindingResult<Vec<SessionId>> {
        self.read(|db|{
            let mut q=db.prepare("SELECT id FROM sessions WHERE source='acp' OR (source='local' AND (created_source='acp'
                OR (created_source IS NULL AND ended_at IS NULL AND EXISTS(SELECT 1 FROM state_meta WHERE key=?||sessions.id))))").map_err(sql)?;
            let rows=q.query_map([local::POLICY_PREFIX],|r|Ok(SessionId(r.get(0)?))).map_err(sql)?;
            rows.collect::<rusqlite::Result<_>>().map_err(sql)
        })
    }
    fn list_lineages(&self) -> BindingResult<Vec<LocalLineage>> {
        self.read(|db| {
            let mut out = Vec::new();
            for id in policy::local_ids(db, false)? {
                if let Some(v) = meta(db, &format!("{}{}", local::POLICY_PREFIX, id.0))?
                    .and_then(|s| decode(&s).ok())
                {
                    if let Some(ids) = v["lineage"].as_array() {
                        out.push(LocalLineage {
                            owner: id,
                            lineage: ids
                                .iter()
                                .filter_map(Value::as_str)
                                .map(SessionId::from)
                                .collect(),
                        });
                    }
                }
            }
            Ok(out)
        })
    }
    fn binding_marks(&self, id: &SessionId, of: Option<&SessionId>) -> BindingResult<BindingMarks> {
        self.read(|db| {
            let policy = meta(db, &format!("{}{}", local::POLICY_PREFIX, id.0))?.is_some();
            let legacy = meta(db, &format!("{}{}", migration::LEGACY_PREFIX, id.0))?.is_some();
            let lineage_owner = of
                .filter(|_| policy || legacy)
                .map(|s| local::local_lineage_owner(db, &s.0).map(SessionId))
                .transpose()
                .map_err(sql)?;
            Ok(BindingMarks {
                policy,
                legacy,
                lineage_owner,
            })
        })
    }
    fn lineage_owner(&self, id: &SessionId) -> BindingResult<SessionId> {
        self.read(|db| {
            local::local_lineage_owner(db, &id.0)
                .map(SessionId)
                .map_err(sql)
        })
    }
    fn conversation_ids(&self, id: &SessionId) -> BindingResult<Vec<SessionId>> {
        self.read(|db| {
            Ok(local::local_conversation_ids(db, &id.0)
                .map_err(sql)?
                .into_iter()
                .map(SessionId)
                .collect())
        })
    }
    fn validate_lineage(&self, b: &SessionBinding) -> BindingResult<SessionId> {
        self.read(|db| {
            local_lineage::validate_local_lineage(db, &policy::encoded(b))
                .map(SessionId)
                .map_err(refusal)
        })
    }
    fn compression_adoptable(&self, b: &SessionBinding) -> BindingResult<bool> {
        self.read(|db| Ok(policy::restorable(db, b)? != *b))
    }
    fn restorable(&self, b: &SessionBinding) -> BindingResult<SessionBinding> {
        self.read(|db| policy::restorable(db, b))
    }
    fn authorize_history(
        &self,
        id: &SessionId,
        profile: &str,
        subject: &str,
        may_create: bool,
        native: Option<bool>,
        owner: Option<&OwnerRule>,
    ) -> BindingResult<bool> {
        if profile != self.profile || subject.is_empty() {
            return Err(refusal("permission_denied"));
        }
        self.read(|db| {
            history::authorize_history(db, &id.0, profile, subject, may_create, native, owner)
        })
    }
    fn api_binding(&self, id: &SessionId) -> BindingResult<Option<ApiBinding>> {
        self.read(|db| api::api_binding(db, &id.0))
    }
    fn declared_session(&self, key: &str) -> BindingResult<Option<SessionId>> {
        self.read(|db| api::declared_session(db, key))
    }
    fn legacy_adoption_scan(&self, owner: &OwnerRule) -> BindingResult<LegacyAdoptionScan> {
        self.read(|db| migration::legacy_adoption_scan(db, owner))
    }
    fn history_binding(&self, id: &SessionId) -> BindingResult<Option<String>> {
        self.read(|db| history::history_binding(db, &id.0))
    }
    fn history_bindings(
        &self,
        ids: &[SessionId],
    ) -> BindingResult<HashMap<SessionId, Option<String>>> {
        self.read(|db| {
            ids.iter()
                .map(|id| Ok((id.clone(), history::history_binding(db, &id.0)?)))
                .collect()
        })
    }
    fn handoff_head(&self, id: &SessionId) -> BindingResult<(Option<SessionId>, SessionId)> {
        self.read(|db| {
            let owner = local::local_lineage_owner(db, &id.0).map_err(sql)?;
            let target = meta(db, &format!("{}{owner}", local::POLICY_PREFIX))?
                .map(|s| decode(&s))
                .transpose()?;
            let start = target
                .as_ref()
                .and_then(|v| v["entry"]["session_id"].as_str());
            Ok((
                start.map(|_| SessionId(owner)),
                SessionId(
                    model_config::compression_tip_on(db, start.unwrap_or(&id.0)).map_err(sql)?,
                ),
            ))
        })
    }
    fn boot_session_ids(&self) -> BindingResult<Vec<SessionId>> {
        self.read(|db| policy::local_ids(db, true))
    }
}
