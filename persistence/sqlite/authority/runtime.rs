//! SQLite session authority. Transactions serialize mutation receipts with their effects.
use super::{
    _mutation::{mutate_with_retirement, DeleteScope},
    _runtime::{
        epoch as fence, refuse, replay_mutation_receipt, session, sql_error, text, write,
        RuntimeResult,
    },
    _runtime_ends as ends, _runtime_guards as guards, _runtime_picks as picks,
    _runtime_retirement as retirement,
};
use crate::persistence::{
    authority::{
        admissions::{GateRefusal, Object},
        runtime::*,
        vocabulary::OwnerRule,
    },
    core::{errors::PersistenceError, identity::SessionId},
    sqlite::conversation::_store::turn_clock::ensure_turn_clock_schema,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

pub fn ensure_runtime_schema(db: &Connection) -> rusqlite::Result<()> {
    ensure_turn_clock_schema(db)?;
    for (column, kind) in [
        ("git_branch", "TEXT"),
        ("git_metadata_generation", "INTEGER DEFAULT 0"),
    ] {
        let present = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name=?1)",
            [column],
            |r| r.get::<_, bool>(0),
        )?;
        if !present {
            db.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {column} {kind}"))?;
        }
    }
    Ok(())
}

/// Keep the process ownership guard alive for the full lifetime of this repository.
pub trait RuntimeOwnership: Send + Sync {
    fn assert_profile_owner(&self) -> RuntimeResult<()>;
    /// A bare repository has no project catalogue and drops donor filings.
    fn active_import_project(&self, _profile: &str, _project: &str) -> bool {
        false
    }
    fn same_history_owner(&self, left: &str, right: &str, rule: Option<&OwnerRule>) -> bool;
}

pub struct SQLiteSessionRuntimeRepository {
    db: Mutex<Connection>,
    ownership: Box<dyn RuntimeOwnership>,
}

impl SQLiteSessionRuntimeRepository {
    pub fn new(mut db: Connection, ownership: Box<dyn RuntimeOwnership>) -> RuntimeResult<Self> {
        write(&mut db, |tx| ensure_runtime_schema(tx).map_err(sql_error))?;
        Ok(Self {
            db: Mutex::new(db),
            ownership,
        })
    }
    fn access<T>(&self, run: impl FnOnce(&mut Connection) -> RuntimeResult<T>) -> RuntimeResult<T> {
        let mut db = self.db.lock().map_err(|_| refuse("storage_unavailable"))?;
        run(&mut db)
    }
    fn read<T>(&self, run: impl FnOnce(&Connection) -> RuntimeResult<T>) -> RuntimeResult<T> {
        self.access(|db| {
            let tx = db.transaction().map_err(sql_error)?;
            let out = run(&tx)?;
            tx.rollback().map_err(sql_error)?;
            Ok(out)
        })
    }
}

fn clock() -> RuntimeResult<f64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| refuse("storage_unavailable"))?
        .as_secs_f64())
}
fn object(v: &Value) -> RuntimeResult<Object> {
    v.as_object()
        .cloned()
        .ok_or_else(|| refuse("storage_unavailable"))
}
fn snapshot(v: &Value) -> RuntimeResult<LocalSnapshot> {
    Ok(LocalSnapshot {
        receipt: object(&v["receipt"])?,
        target: v["target"]
            .as_str()
            .ok_or_else(|| refuse("storage_unavailable"))?
            .into(),
        target_revision: v["target_revision"]
            .as_i64()
            .ok_or_else(|| refuse("storage_unavailable"))?,
    })
}

impl SessionRuntimeRepository for SQLiteSessionRuntimeRepository {
    fn begin_epoch(&self, instance_id: &str) -> Result<i64, PersistenceError> {
        self.access(|db| {
            ends::begin_runtime_epoch(db, instance_id, || self.ownership.assert_profile_owner())
        })
    }
    fn prepare_mutation(
        &self,
        epoch: i64,
        principal_id: &str,
        session_id: &str,
        request_id: &str,
        expected_revision: i64,
        command: &MutationCommand,
        expected_generation: Option<i64>,
        live_guard: Option<&GateRefusal>,
    ) -> Result<MutationPreparation, PersistenceError> {
        if command.changes_policy() {
            self.ownership.assert_profile_owner()?;
        }
        self.read(|db| {
            for v in [principal_id, session_id, request_id] {
                text(v)?;
            }
            fence(db, epoch)?;
            let (key, digest) = mutation_receipt_key(
                principal_id,
                session_id,
                request_id,
                command.operation(),
                &command.payload(),
                Some(expected_revision),
                expected_generation,
            );
            if let Some(v) = replay_mutation_receipt(db, &key, &digest)? {
                return Ok(MutationPreparation::MutationOutcome(MutationOutcome {
                    result: object(&v)?,
                    replayed: true,
                    gone: None,
                }));
            }
            if let Some(gate) = live_guard {
                return Err(gate.refusal().into());
            }
            let (rev, generation) = session(db, session_id)?;
            if rev != expected_revision {
                return Err(refuse("revision_conflict"));
            }
            if expected_generation.is_some_and(|n| n != generation) {
                return Err(refuse("stale_generation"));
            }
            let branch = matches!(command, MutationCommand::Branch(_));
            let v = picks::local_snapshot(db, session_id, !branch)?;
            if (branch
                || command.changes_policy()
                || matches!(command, MutationCommand::Compress(_)))
                && v["receipt"]["principal_id"] != principal_id
            {
                return Err(refuse("permission_denied"));
            }
            if branch {
                let target = v["target"]
                    .as_str()
                    .ok_or_else(|| refuse("storage_unavailable"))?;
                guards::require_branchable(db, &[session_id.to_owned(), target.to_owned()])?;
            }
            Ok(MutationPreparation::LocalSnapshot(snapshot(&v)?))
        })
    }
    fn mutate(
        &self,
        epoch: i64,
        principal_id: &str,
        session_id: &str,
        request_id: &str,
        expected_revision: i64,
        command: &MutationCommand,
        expected_generation: Option<i64>,
        live_guard: Option<&GateRefusal>,
        history: Option<&HistoryWrite>,
        prepared: Option<&PreparedMutation>,
        media_root: Option<&str>,
        owner: Option<&OwnerRule>,
    ) -> Result<MutationOutcome, PersistenceError> {
        if let MutationCommand::Import(batch) = command {
            let Some(HistoryWrite::ImportControl(control)) = history else {
                return Err(refuse("runtime_coordination_required"));
            };
            if prepared.is_some() || media_root.is_some() {
                return Err(refuse("invalid_params"));
            }
            if let Some(gate) = live_guard {
                return Err(gate.refusal().into());
            }
            let epoch = u64::try_from(epoch).map_err(|_| refuse("stale_epoch"))?;
            if batch.sessions.len()
                > crate::persistence::housekeeping::maintenance::IMPORT_MAX_SESSIONS
            {
                return Err(refuse("invalid_params"));
            }
            self.ownership.assert_profile_owner()?;
            let mut projects = batch
                .sessions
                .iter()
                .filter_map(|row| row["project_id"].as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<std::collections::BTreeSet<_>>();
            projects.retain(|p| {
                self.ownership
                    .active_import_project(&control.actor.profile_id, p)
            });
            return self.access(|db| {
                let v = super::_mutation::import_mutation(
                    db,
                    epoch,
                    principal_id,
                    session_id,
                    request_id,
                    expected_revision,
                    command,
                    expected_generation,
                    control,
                    owner,
                    &projects,
                )?;
                Ok(MutationOutcome {
                    result: object(&v["result"])?,
                    replayed: v["replayed"] == true,
                    gone: None,
                })
            });
        }
        let deleting = command.operation() == "delete";
        if history.is_some()
            || (!deleting && (owner.is_some() || media_root.is_some()))
            || (deleting && prepared.is_some())
        {
            return Err(refuse("runtime_coordination_required"));
        }
        if let Some(gate) = live_guard {
            return Err(gate.refusal().into());
        }
        let same_owner = |a: &str, b: &str| self.ownership.same_history_owner(a, b, owner);
        let scope = deleting.then_some(DeleteScope {
            same_owner: &same_owner,
            media_root: media_root.map(std::path::Path::new),
        });
        if deleting || command.changes_policy() || matches!(command, MutationCommand::Compress(_)) {
            self.ownership.assert_profile_owner()?
        }
        let owner = u64::try_from(epoch).map_err(|_| refuse("stale_epoch"))?;
        let mut args = json!({"operation":command.operation(),"payload":command.payload()});
        if let Some(p) = prepared {
            let mut values = p.values.clone();
            values.insert("snapshot".into(),json!({"receipt":p.snapshot.receipt,"target":p.snapshot.target,"target_revision":p.snapshot.target_revision}));
            args["prepared"] = Value::Object(values);
        }
        self.access(|db| {
            let v = mutate_with_retirement(
                db,
                owner,
                principal_id,
                session_id,
                request_id,
                expected_revision,
                &args,
                expected_generation,
                scope,
            )?;
            let gone = if let Some(info) = v["gone"].as_object() {
                let session_ids = info
                    .get("session_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect();
                let reason = info
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("session_deleted")
                    .into();
                Some(SessionGone {
                    session_ids,
                    reason,
                })
            } else {
                None
            };
            Ok(MutationOutcome {
                result: object(&v["result"])?,
                replayed: v["replayed"] == true,
                gone,
            })
        })
    }
    fn defer_model_pick(
        &self,
        epoch: i64,
        key: &str,
        digest: &str,
        session_id: &str,
        pick: &DeferredPick,
    ) -> Result<Object, PersistenceError> {
        self.access(|db| {
            write(db, |tx| {
                picks::defer_pick(tx, epoch, key, digest, session_id, pick)
            })
        })
    }
    fn forget_deferred_pick(&self, session_id: &str, stored: &str) -> Result<(), PersistenceError> {
        self.access(|db| picks::forget_deferred_pick(db, session_id, stored))
    }
    fn mark_deferred_pick_asked(
        &self,
        session_id: &str,
        stored: &str,
        confirm: &str,
    ) -> Result<(), PersistenceError> {
        self.access(|db| picks::mark_deferred_pick_asked(db, session_id, stored, confirm))
    }
    fn replace_deferred_pick(
        &self,
        session_id: &str,
        stored: &str,
        pick: &Object,
    ) -> Result<String, PersistenceError> {
        self.access(|db| picks::replace_deferred_pick(db, session_id, stored, pick))
    }
    fn commit_chat_pick(
        &self,
        epoch: i64,
        key: &str,
        digest: &str,
        session_id: &str,
        params: &ChatPickParams,
        result: &Object,
    ) -> Result<Object, PersistenceError> {
        self.access(|db| {
            write(db, |tx| {
                picks::commit_chat_pick(tx, epoch, key, digest, session_id, params, result)
            })
        })
    }
    fn commit_refreshed_policy(
        &self,
        epoch: i64,
        session_id: &str,
        old: &Object,
        new: &Object,
        generation: i64,
    ) -> Result<i64, PersistenceError> {
        self.access(|db| {
            write(db, |tx| {
                picks::commit_refreshed_policy(tx, epoch, session_id, old, new, generation)
            })
        })
    }
    fn store_viewer_close(
        &self,
        epoch: i64,
        session_id: &str,
        record: &str,
    ) -> Result<(), PersistenceError> {
        self.access(|db| write(db, |tx| ends::persist_close(tx, epoch, session_id, record)))
    }
    fn forget_viewer_close(
        &self,
        epoch: i64,
        session_id: &str,
        record: &str,
    ) -> Result<bool, PersistenceError> {
        self.access(|db| {
            write(db, |tx| {
                ends::forget_persisted_close(tx, epoch, session_id, record)
            })
        })
    }
    fn forget_finished_viewer_closes(&self, epoch: i64) -> Result<i64, PersistenceError> {
        self.access(|db| write(db, |tx| Ok(ends::forget_finished_closes(tx, epoch)? as i64)))
    }
    fn end_unless_ledger_busy(
        &self,
        session_id: &str,
        session_key: Option<&str>,
        end_reason: &str,
    ) -> Result<bool, PersistenceError> {
        self.access(|db| {
            write(db, |tx| {
                ends::end_unless_ledger_busy(tx, session_id, session_key, end_reason, clock()?)
            })
        })
    }
    fn end_after_settlement(
        &self,
        epoch: i64,
        session_id: &str,
        admission_id: &str,
        generation: i64,
        admission_epoch: i64,
        reason: &str,
    ) -> Result<bool, PersistenceError> {
        self.access(|db| {
            write(db, |tx| {
                ends::finalize_webhook(
                    tx,
                    epoch,
                    session_id,
                    admission_id,
                    generation,
                    admission_epoch,
                    reason,
                    clock()?,
                )
            })
        })
    }
    fn current_epoch(&self) -> Result<Option<i64>, PersistenceError> {
        self.read(ends::current_epoch)
    }
    fn has_mutation_receipt(
        &self,
        principal_id: &str,
        session_id: &str,
        request_id: &str,
    ) -> Result<bool, PersistenceError> {
        self.read(|db| retirement::has_mutation_receipt(db, principal_id, session_id, request_id))
    }
    fn deferred_pick(
        &self,
        session_id: &str,
    ) -> Result<Option<StoredDeferredPick>, PersistenceError> {
        self.read(|db| picks::deferred_pick(db, session_id))
    }
    fn prepare_chat_pick(
        &self,
        epoch: i64,
        key: &str,
        digest: &str,
        session_id: &str,
        params: &ChatPickParams,
    ) -> Result<ChatPickPreparation, PersistenceError> {
        self.read(|db| picks::prepare_chat_pick(db, epoch, key, digest, session_id, params))
    }
    fn policy_picks(&self, session_id: &str) -> Result<HashSet<String>, PersistenceError> {
        self.read(|db| picks::policy_picks(db, session_id))
    }
    fn retired_session(&self, session_id: &str) -> Result<bool, PersistenceError> {
        self.read(|db| retirement::retired_session(db, session_id))
    }
    fn first_generation(
        &self,
        chain: &GenerationChain,
        pinned: Option<&PinnedIdentity>,
        start: i64,
    ) -> Result<GenerationPick, PersistenceError> {
        self.read(|db| retirement::first_generation(db, chain, pinned, start))
    }
    fn expiring_retirements(
        &self,
        session_ids: &[String],
    ) -> Result<HashSet<String>, PersistenceError> {
        self.read(|db| retirement::expiring_retirements(db, session_ids))
    }
    fn viewer_close(&self, session_id: &str) -> Result<Option<String>, PersistenceError> {
        self.read(|db| ends::stored_close(db, session_id))
    }
    fn viewer_closes(&self) -> Result<Vec<(String, String)>, PersistenceError> {
        self.read(ends::stored_closes)
    }
    fn pending_ledger_status(&self, session_key: &str) -> Result<Option<String>, PersistenceError> {
        self.read(|db| ends::pending_ledger_status(db, session_key))
    }
    fn delete_footprint(
        &self,
        session_id: &SessionId,
        owner: Option<&OwnerRule>,
    ) -> Result<DeleteFootprint, PersistenceError> {
        self.read(|db| {
            guards::delete_footprint(db, &session_id.0, &|a, b| {
                self.ownership.same_history_owner(a, b, owner)
            })
        })
    }
}

impl PolicyRuntime for SQLiteSessionRuntimeRepository {
    fn current_policy(
        &self,
        epoch: i64,
        profile: &str,
        principal: &str,
        sid: &str,
        generation: i64,
    ) -> RuntimeResult<Option<Value>> {
        self.ownership.assert_profile_owner()?;
        self.read(|db| {
            fence(db, epoch)?;
            if session(db, sid)?.1 != generation {
                return Ok(None);
            }
            let current = picks::local_snapshot(db, sid, false)?;
            let receipt = &current["receipt"];
            if receipt["profile_id"] != profile
                || receipt["principal_id"] != principal
                || receipt["session_id"] != sid
            {
                return Err(refuse("permission_denied"));
            }
            if !receipt["policy"].is_object() {
                return Err(refuse("storage_unavailable"));
            }
            Ok(Some(receipt["policy"].clone()))
        })
    }
}

impl CompressionRuntime for SQLiteSessionRuntimeRepository {
    fn compression_input(
        &self,
        epoch: i64,
        profile: &str,
        principal: &str,
        sid: &str,
        snapshot: &Value,
    ) -> RuntimeResult<(Vec<Value>, String)> {
        self.ownership.assert_profile_owner()?;
        self.read(|db| {
            fence(db, epoch)?;
            let current = picks::validate_prepared(db, sid, snapshot)?;
            if current["receipt"]["profile_id"] != profile
                || current["receipt"]["principal_id"] != principal
            {
                return Err(refuse("permission_denied"));
            }
            let target = current["target"]
                .as_str()
                .ok_or_else(|| refuse("storage_unavailable"))?;
            super::_mutation_publish::compression_input(db, target)
        })
    }
    fn compression_current(
        &self,
        epoch: i64,
        profile: &str,
        principal: &str,
        sid: &str,
        target: &str,
        generation: i64,
    ) -> RuntimeResult<bool> {
        self.ownership.assert_profile_owner()?;
        self.read(|db| {
            fence(db, epoch)?;
            if session(db, sid)?.1 != generation {
                return Ok(false);
            }
            let current = picks::local_snapshot(db, sid, false)?;
            Ok(current["target"] == target
                && current["receipt"]["profile_id"] == profile
                && current["receipt"]["principal_id"] == principal)
        })
    }
}

impl ResetRuntime for SQLiteSessionRuntimeRepository {
    fn reset_binding(
        &self,
        epoch: i64,
        profile: &str,
        principal: &str,
        sid: &str,
    ) -> RuntimeResult<(i64, crate::persistence::authority::bindings::SessionBinding)> {
        self.ownership.assert_profile_owner()?;
        self.read(|db| {
            fence(db, epoch)?;
            let snapshot = picks::local_snapshot(db, sid, false)?;
            let binding = super::_local::receipt(db, sid)?;
            if binding.profile_id != profile || binding.principal_id != principal {
                return Err(refuse("permission_denied"));
            }
            if snapshot["target"] != binding.current_target().0 {
                return Err(refuse("chain_moved"));
            }
            super::_local::routed(db, &binding)?;
            Ok((session(db, sid)?.1, binding))
        })
    }
}

fn pick_state(db: &Connection, s: PickScope<'_>) -> RuntimeResult<PickState> {
    fence(db, s.epoch)?;
    let snapshot = picks::local_snapshot(db, s.sid, false)?;
    let receipt = &snapshot["receipt"];
    if receipt["profile_id"] != s.profile
        || receipt["principal_id"] != s.principal
        || receipt["session_id"] != s.sid
    {
        return Err(refuse("permission_denied"));
    }
    if !receipt["policy"].is_object() {
        return Err(refuse("storage_unavailable"));
    }
    let (revision, generation) = session(db, s.sid)?;
    Ok(PickState {
        revision,
        generation,
        policy: receipt["policy"].clone(),
        pending: picks::deferred_pick(db, s.sid)?,
    })
}
impl DeferredRuntime for SQLiteSessionRuntimeRepository {
    fn pick_state(&self, s: PickScope<'_>) -> RuntimeResult<PickState> {
        self.ownership.assert_profile_owner()?;
        self.read(|db| pick_state(db, s))
    }
    fn queue_busy(
        &self,
        s: PickScope<'_>,
        revision: i64,
        generation: i64,
        p: &DeferredPick,
    ) -> RuntimeResult<Object> {
        self.ownership.assert_profile_owner()?;
        self.access(|db| {
            write(db, |tx| {
                let current = pick_state(tx, s)?;
                if p.principal_id != s.principal {
                    return Err(refuse("permission_denied"));
                }
                let (key, digest) = mutation_receipt_key(
                    s.principal,
                    s.sid,
                    &p.request_id,
                    p.operation.as_str(),
                    &p.payload,
                    Some(revision),
                    Some(generation),
                );
                if let Some(v) = replay_mutation_receipt(tx, &key, &digest)? {
                    return object(&v);
                }
                if current.revision != revision {
                    return Err(refuse("revision_conflict"));
                }
                if current.generation != generation {
                    return Err(refuse("stale_generation"));
                }
                match picks::local_snapshot(tx, s.sid, true) {
                    Err(e) if e.refusal_reason() == Some("session_busy") => {}
                    Err(e) => return Err(e),
                    Ok(_) => return Err(refuse("revision_conflict")),
                }
                picks::defer_pick(tx, s.epoch, &key, &digest, s.sid, p)
            })
        })
    }
    fn settle_pick(
        &self,
        s: PickScope<'_>,
        state: &PickState,
        remainder: Option<&Object>,
    ) -> RuntimeResult<()> {
        self.ownership.assert_profile_owner()?;
        self.access(|db| {
            write(db, |tx| {
                let cur = pick_state(tx, s)?;
                let raw = &state
                    .pending
                    .as_ref()
                    .ok_or_else(|| refuse("invalid_params"))?
                    .stored;
                if cur.revision != state.revision
                    || cur.generation != state.generation
                    || cur.policy != state.policy
                    || cur.pending.as_ref().map(|v| &v.stored) != Some(raw)
                {
                    return Err(refuse("revision_conflict"));
                }
                picks::local_snapshot(tx, s.sid, true)?;
                if let Some(rest) = remainder {
                    picks::replace_deferred_pick(tx, s.sid, raw, rest)?;
                } else {
                    picks::forget_deferred_pick(tx, s.sid, raw)?;
                    if picks::deferred_pick(tx, s.sid)?.is_some() {
                        return Err(refuse("revision_conflict"));
                    }
                }
                Ok(())
            })
        })
    }
}

impl RefreshRuntime for SQLiteSessionRuntimeRepository {
    fn assert_refresh_epoch(&self, epoch: i64) -> RuntimeResult<()> {
        self.ownership.assert_profile_owner()?;
        self.read(|db| fence(db, epoch))
    }
    fn commit_refresh_scoped(
        &self,
        s: PickScope<'_>,
        state: &PickState,
        new: &Object,
    ) -> RuntimeResult<i64> {
        self.ownership.assert_profile_owner()?;
        self.access(|db| {
            write(db, |tx| {
                let current = pick_state(tx, s)?;
                if current.revision != state.revision
                    || current.generation != state.generation
                    || current.policy != state.policy
                {
                    return Err(refuse("revision_conflict"));
                }
                picks::commit_refreshed_policy(
                    tx,
                    s.epoch,
                    s.sid,
                    state
                        .policy
                        .as_object()
                        .ok_or_else(|| refuse("invalid_params"))?,
                    new,
                    state.generation,
                )
            })
        })
    }
}
