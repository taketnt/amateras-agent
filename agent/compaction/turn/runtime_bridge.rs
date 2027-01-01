//! Connect session compaction to an explicitly supplied worker owner.
//! The bridge itself performs no discovery, transport, or service login.
use super::super::{
    conversation_compression_archive::{ArchiveWriter, CommitOptions, Compaction, RowStamp},
    conversation_compression_deadline::{
        compression_deadline_scope, monotonic_seconds, resolve_context_compression_hard_ceiling,
        resolve_context_compression_timeouts,
    },
    conversation_compression_fence::CompressionCommitFence,
    conversation_compression_lease::LockApi,
    conversation_compression_store::ConversationReader,
    policy::{CompactionPolicy, DEFAULT_IMAGE_COST},
    session::CompactionSession,
};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex, MutexGuard,
    },
    time::Duration,
};

pub fn engine_policy(context_length: usize, threshold_tokens: usize) -> CompactionPolicy {
    let mut policy =
        CompactionPolicy::from_config(&Value::Null, Some(context_length), None, DEFAULT_IMAGE_COST);
    if threshold_tokens > 0 {
        policy.threshold = threshold_tokens;
    }
    policy
}

pub fn agent_compaction_session(
    owned: Option<&CompactionSession>,
    context_length: usize,
    threshold_tokens: usize,
) -> Cow<'_, CompactionSession> {
    match owned {
        Some(session) => Cow::Borrowed(session),
        None => Cow::Owned(CompactionSession::new(engine_policy(
            context_length,
            threshold_tokens,
        ))),
    }
}
pub fn reset_engine_compaction_session(session: Option<&mut CompactionSession>) {
    if let Some(session) = session {
        session.reset();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RotationState {
    Chain,
    MissedRoute,
    CacheTier,
    MissHistory,
    Goal,
    Heartbeat,
    Loop,
}

pub fn carry_compression_automation(
    old: &str,
    new: &str,
    managed_worker: bool,
    mut carry: impl FnMut(RotationState, &str, &str) -> Result<(), String>,
) -> Result<(), String> {
    use RotationState::*;
    for state in [Chain, MissedRoute, CacheTier, MissHistory] {
        carry(state, old, new)?;
    }
    if !managed_worker {
        for state in [Goal, Heartbeat, Loop] {
            if carry(state, old, new).is_err() {
                eprintln!("Failed to migrate {state:?} after compression");
            }
        }
    }
    Ok(())
}

const HANDOFF_FIELDS: &[&str] = &[
    "timestamp",
    "display_kind",
    "display_metadata",
    "_row_id",
    "_submit_row_session_id",
    "_merged_turn_prefix",
    "message_uid",
    "_absorbed_message_uids",
    "_tool_call_uids",
    "_tool_call_uid",
    "_merged_durable_rows",
    "_unnamed_durable_rows",
    "_retired_durable_rows",
    "_db_row_snapshot",
    "_canonical_row",
    "_restored_from_store",
    "_tool_write_retry",
    "role",
    "content",
    "tool_name",
    "tool_calls",
    "tool_call_id",
    "token_count",
    "finish_reason",
    "reasoning",
    "reasoning_content",
    "reasoning_details",
    "codex_reasoning_items",
    "codex_message_items",
    "platform_message_id",
    "message_id",
    "observed",
    "effect_disposition",
    "_compressed_summary",
    "api_content",
    "_canonical_content",
    "data_use",
    "_absorbed_row_ids",
    "_compressed_summary_has_user_turn",
];
const DIGEST_FIELDS: &[&str] = &[
    "role",
    "_row_id",
    "message_uid",
    "_db_persisted",
    "_db_row_snapshot",
];

fn persisted(row: &Value) -> bool {
    super::super::row_kinds::truthy(&row["_db_persisted"])
}
fn project(row: &Value, cas: bool) -> Value {
    let Some(map) = row.as_object() else {
        return row.clone();
    };
    let digest = cas && row["_db_row_snapshot"].is_string();
    let fields = if digest {
        DIGEST_FIELDS
    } else {
        HANDOFF_FIELDS
    };
    Value::Object(
        map.iter()
            .filter(|(key, _)| {
                fields.contains(&key.as_str()) || (cas && key.as_str() == "_db_persisted")
            })
            .map(|(key, v)| (key.clone(), v.clone()))
            .collect(),
    )
}

pub fn handoff_rows(messages: &[Value]) -> Vec<Value> {
    messages.iter().map(|row| project(row, false)).collect()
}

pub fn held_cas_rows(messages: &[Value]) -> Vec<Value> {
    messages
        .iter()
        .filter(|row| row.is_object() && persisted(row))
        .map(|row| project(row, true))
        .collect()
}

pub fn sync_persisted_markers(target: &mut [Value], source: &[Value]) {
    for row in source
        .iter()
        .filter(|row| row.is_object() && persisted(row))
    {
        let mut exact = false;
        for require_exact in [true, false] {
            if require_exact && row["timestamp"].is_null() {
                continue;
            }
            for other in target.iter_mut() {
                if !other.is_object()
                    || persisted(other)
                    || other["role"] != row["role"]
                    || other["content"] != row["content"]
                {
                    continue;
                }
                if other["timestamp"] != row["timestamp"]
                    && (require_exact
                        || (!other["timestamp"].is_null() && !row["timestamp"].is_null()))
                {
                    continue;
                }
                other["_db_persisted"] = true.into();
                exact |= require_exact;
            }
            if exact {
                break;
            }
        }
    }
}

fn annotations(rows: &mut [Value], stamps: &Value) -> Result<(), String> {
    let stamps = stamps.as_array().ok_or("missing row annotations")?;
    if rows.len() != stamps.len()
        || !rows.iter().all(Value::is_object)
        || !stamps.iter().all(Value::is_object)
    {
        return Err("invalid row annotations".into());
    }
    for (row, stamp) in rows.iter_mut().zip(stamps) {
        let object = row.as_object_mut().unwrap();
        for (key, v) in stamp.as_object().unwrap() {
            if v.is_null() {
                object.remove(key);
            } else {
                object.insert(key.clone(), v.clone());
            }
        }
    }
    Ok(())
}

pub trait CompressionOwner: Send {
    fn scope(&self) -> &Value;
    fn apply(&mut self, operation: &str, payload: Value) -> Result<Value, String>;
    fn compaction_prompt(&self) -> bool {
        false
    }
    fn successor_epoch(&self) -> Option<&Value> {
        None
    }
    fn update_system_prompt(&mut self, session_id: &str, prompt: &str) -> Result<(), String>;
}

#[derive(Default, Clone, Copy, Debug)]
pub struct HistoryOptions {
    pub include_ancestors: bool,
    pub include_inactive: bool,
    pub repair_alternation: bool,
    pub include_row_ids: bool,
    pub include_compacted: bool,
}

/// Serialize capability checks, adoption and journaling in the same critical section.
pub struct RuntimeSessionCompression<H> {
    owner: Mutex<H>,
    rewrites: AtomicUsize,
    annotation_failures: AtomicUsize,
}

fn required(value: &Value, key: &str) -> Result<Value, String> {
    value
        .get(key)
        .cloned()
        .ok_or_else(|| format!("missing owner reply field {key}"))
}
fn check_scope(owner: &impl CompressionOwner, sid: &str) -> Result<(), String> {
    if sid.is_empty() || owner.scope()["session_id"] != sid {
        Err("permission_denied".into())
    } else {
        Ok(())
    }
}
fn prompt_supported(owner: &impl CompressionOwner) -> bool {
    owner.compaction_prompt()
        && owner
            .successor_epoch()
            .is_none_or(|v| v.is_null() || v == &owner.scope()["epoch"])
}

pub fn compression_receipt_journal(
    scope: &Value,
    mut candidate: Value,
    result: &Value,
) -> Result<Value, String> {
    let assignment = &result["worker_assignment"];
    if super::super::row_kinds::truthy(assignment) {
        let Some(parent) = scope["session_id"].as_str().filter(|v| !v.is_empty()) else {
            return Err("outbox_scope_mismatch".into());
        };
        if assignment["parent"] != parent {
            return Err("outbox_scope_mismatch".into());
        }
        let child = assignment["session_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("invalid assignment")?;
        let mut adopted = scope.clone();
        adopted["session_id"] = child.into();
        candidate
            .as_object_mut()
            .ok_or("invalid journal entry")?
            .insert("scope".into(), adopted);
    }
    Ok(candidate)
}

impl<H: CompressionOwner> RuntimeSessionCompression<H> {
    pub fn new(owner: H) -> Self {
        Self {
            owner: Mutex::new(owner),
            rewrites: AtomicUsize::new(0),
            annotation_failures: AtomicUsize::new(0),
        }
    }
    pub fn context_rewrites(&self) -> usize {
        self.rewrites.load(Ordering::Relaxed)
    }
    pub fn annotation_failures(&self) -> usize {
        self.annotation_failures.load(Ordering::Relaxed)
    }
    fn lock(&self) -> Result<MutexGuard<'_, H>, String> {
        self.owner
            .lock()
            .map_err(|_| "compression owner lock poisoned".into())
    }
    fn scoped(&self, sid: &str, operation: &str, payload: Value) -> Result<Value, String> {
        let mut owner = self.lock()?;
        check_scope(&*owner, sid)?;
        owner.apply(operation, payload)
    }
    fn lineage(&self, sid: &str, field: &str) -> Result<Value, String> {
        required(
            &self
                .lock()?
                .apply("compression.lineage", json!({"target":sid}))?,
            field,
        )
    }
    pub fn append_compression_messages(
        &self,
        sid: &str,
        rows: &mut [Value],
        lock_holder: Option<&str>,
        turn_holder: Option<&str>,
        ttl: f64,
    ) -> Result<usize, String> {
        let response=self.scoped(sid,"compression.append",json!({"messages":rows,
            "compression_lock_holder":lock_holder,"turn_lease_holder":turn_holder,"turn_lease_ttl_seconds":ttl}))?;
        annotations(rows, &response["annotations"])?;
        response["count"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| "invalid append count".into())
    }
    pub fn get_session(&self, sid: &str) -> Result<Value, String> {
        let mut owner = self.lock()?;
        let current = owner.scope()["session_id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or("permission_denied")?
            .to_owned();
        if sid != current {
            let reply = owner.apply("compression.lineage", json!({"target":current}))?;
            if !reply["readable_ids"]
                .as_array()
                .is_some_and(|a| a.iter().any(|id| id == sid))
            {
                return Err("permission_denied".into());
            }
        }
        required(
            &owner.apply("compression.context", json!({"target":sid}))?,
            "session",
        )
    }
    pub fn get_compression_lineage(&self, sid: &str) -> Result<Value, String> {
        self.lineage(sid, "lineage")
    }
    pub fn get_conversation_root(&self, sid: &str) -> Result<Value, String> {
        self.lineage(sid, "root")
    }
    pub fn get_tool_rotation_root(&self, sid: &str) -> Result<Value, String> {
        self.lineage(sid, "tool_root")
    }
    pub fn get_compression_tip(&self, sid: &str) -> Result<Value, String> {
        self.lineage(sid, "tip")
    }
    pub fn resolve_resume_session_id(&self, sid: &str) -> Result<Value, String> {
        self.lineage(sid, "resume")
    }
    pub fn declared_scope_identity(&self, sid: &str) -> Result<Vec<Value>, String> {
        self.lineage(sid, "identity")?
            .as_array()
            .cloned()
            .ok_or_else(|| "invalid scope identity".into())
    }
    pub fn is_explicit_fork_child(&self, sid: &str) -> Result<bool, String> {
        self.declared_scope_identity(sid)?
            .first()
            .and_then(Value::as_bool)
            .ok_or_else(|| "invalid fork identity".into())
    }
    pub fn latest_conversation_boundary(&self, key: &str, source: &str) -> Result<Value, String> {
        required(
            &self.lock()?.apply(
                "compression.boundary",
                json!({"session_key":key,"source":source}),
            )?,
            "value",
        )
    }
    pub fn get_messages_as_conversation(
        &self,
        sid: &str,
        opts: HistoryOptions,
    ) -> Result<Vec<Value>, String> {
        let response = self.lock()?.apply(
            "compression.history",
            json!({"target":sid,
            "include_ancestors":opts.include_ancestors,"include_inactive":opts.include_inactive,
            "repair_alternation":opts.repair_alternation,"include_row_ids":opts.include_row_ids,
            "include_compacted":opts.include_compacted}),
        )?;
        response["messages"]
            .as_array()
            .cloned()
            .ok_or_else(|| "invalid compression history".into())
    }
    pub fn get_active_message_watermark(&self, sid: &str) -> Result<Value, String> {
        required(
            &self.scoped(sid, "compression.watermark", json!({}))?,
            "value",
        )
    }
    pub fn owner_takes_compaction_prompt(&self) -> Result<bool, String> {
        Ok(prompt_supported(&*self.lock()?))
    }

    pub fn archive_and_compact(
        &self,
        sid: &str,
        rows: &mut [Value],
        opts: &CommitOptions,
    ) -> Result<Value, String> {
        let objects = |list: &[Value]| {
            list.iter()
                .filter(|v| v.is_object())
                .cloned()
                .collect::<Vec<Value>>()
        };
        let mut payload = json!({
            "messages":handoff_rows(rows),"model_config_patch":opts.model_config_patch,
            "watermark":opts.watermark,"lock_holder":opts.lock_holder,"tail_count":opts.tail_count,
            "carried_messages":objects(&opts.carried_messages),
            "covered_ids":opts.coverage.as_ref().map(|v|&v.covered_ids),
            "unresolved_held":opts.coverage.as_ref().map(|v|objects(&v.unresolved)),
            "held_for_cas":opts.held_for_cas.as_deref().map(held_cas_rows)
        });
        let response = {
            let mut owner = self.lock()?;
            check_scope(&*owner, sid)?;
            let atomic = opts.system_prompt.is_some() && prompt_supported(&*owner);
            if atomic {
                payload["system_prompt"] = json!(opts.system_prompt);
            }
            let response = owner.apply("compression.archive", payload)?;
            if let Some(prompt) = opts.system_prompt.as_deref().filter(|_| !atomic) {
                if owner.update_system_prompt(sid, prompt).is_err() {
                    eprintln!("Compression committed but its prompt was not stored");
                }
            }
            response
        };
        // The write committed. Failed annotations must not cause a second archive.
        self.rewrites.fetch_add(1, Ordering::Relaxed);
        if annotations(rows, &response["annotations"]).is_err() {
            self.annotation_failures.fetch_add(1, Ordering::Relaxed);
            eprintln!("Compression committed but owner row annotations could not be applied");
        }
        Ok(response["value"].clone())
    }

    pub fn publish_compression_child(
        &self,
        parent: &str,
        child: &str,
        source: &str,
        rows: &mut [Value],
        opts: &Value,
    ) -> Result<(), String> {
        let mut payload = json!({"child_session_id":child,"source":source,"messages":handoff_rows(rows),
            "require_compression_lease":true,"require_lease_refresh":false,"lease_ttl_seconds":300.0});
        for k in [
            "model",
            "model_config",
            "system_prompt",
            "cwd",
            "profile_name",
            "compression_lock_holder",
            "watermark",
            "watermark_ceiling",
        ] {
            payload[k] = opts[k].clone();
        }
        for k in [
            "require_compression_lease",
            "require_lease_refresh",
            "lease_ttl_seconds",
            "excluded_tail_ids",
            "excluded_tail_uids",
        ] {
            if !opts[k].is_null() {
                payload[k] = opts[k].clone();
            }
        }
        let response = self.scoped(parent, "compression.publish", payload)?;
        annotations(rows, &response["annotations"])
    }

    pub fn reopen_orphaned_compression_session(&self, sid: &str) -> Result<Value, String> {
        required(&self.scoped(sid, "compression.reopen", json!({}))?, "value")
    }
    pub fn get_compression_lock_holder(&self, sid: &str) -> Result<Value, String> {
        required(
            &self.scoped(sid, "compression.lock.holder", json!({}))?,
            "value",
        )
    }
    pub fn record_compression_failure_cooldown(
        &self,
        sid: &str,
        until: f64,
        error: Option<&str>,
    ) -> Result<(), String> {
        self.scoped(
            sid,
            "compression.cooldown.record",
            json!({"cooldown_until":until,"error":error}),
        )
        .map(drop)
    }
    pub fn restore_compression_failure_cooldown_row(
        &self,
        sid: &str,
        snapshot: &Value,
    ) -> Result<(), String> {
        self.scoped(
            sid,
            "compression.cooldown.restore",
            json!({"snapshot":snapshot}),
        )
        .map(drop)
    }
    pub fn clear_compression_failure_cooldown(&self, sid: &str) -> Result<(), String> {
        self.scoped(sid, "compression.cooldown.clear", json!({}))
            .map(drop)
    }
    pub fn set_compression_fallback_streak(&self, sid: &str, streak: i64) -> Result<(), String> {
        self.scoped(sid, "compression.fallback", json!({"value":streak.max(0)}))
            .map(drop)
    }
    pub fn set_compression_ineffective_count(&self, sid: &str, count: i64) -> Result<(), String> {
        self.scoped(
            sid,
            "compression.ineffective",
            json!({"value":count.max(0)}),
        )
        .map(drop)
    }
    pub fn set_compression_recovery_deadline(
        &self,
        sid: &str,
        deadline: Option<f64>,
    ) -> Result<(), String> {
        let value = deadline.filter(|v| v.is_finite() && *v > 0.);
        self.scoped(sid, "compression.recovery", json!({"value":value}))
            .map(drop)
    }
    fn lease_op(&self, sid: &str, op: &str, holder: &str, ttl: f64) -> Result<bool, String> {
        self.scoped(sid, op, json!({"holder":holder,"ttl_seconds":ttl}))?["value"]
            .as_bool()
            .ok_or_else(|| "invalid lease result".into())
    }
}

impl<H: CompressionOwner> ArchiveWriter for RuntimeSessionCompression<H> {
    fn compact(&mut self, request: &mut Compaction) -> Result<Option<Vec<RowStamp>>, String> {
        self.archive_and_compact(
            &request.session_id,
            &mut request.replacements,
            &request.options,
        )?;
        Ok(None)
    }
}

impl<H: CompressionOwner> ConversationReader for RuntimeSessionCompression<H> {
    fn active_watermark(&self, sid: &str) -> Result<Option<i64>, String> {
        let watermark = self.get_active_message_watermark(sid)?;
        if watermark.is_null() {
            return Ok(None);
        }
        watermark
            .as_i64()
            .map(Some)
            .ok_or_else(|| "invalid active message watermark".into())
    }
    fn read_conversation(&self, sid: &str, include_row_ids: bool) -> Result<Vec<Value>, String> {
        self.get_messages_as_conversation(
            sid,
            HistoryOptions {
                include_row_ids,
                ..Default::default()
            },
        )
    }
}

impl<H: CompressionOwner> LockApi for RuntimeSessionCompression<H> {
    fn conversation_reader(&self) -> Option<&dyn ConversationReader> {
        Some(self)
    }
    fn try_acquire_compression_lock(
        &self,
        sid: &str,
        holder: &str,
        ttl: f64,
    ) -> Result<bool, String> {
        self.lease_op(sid, "compression.lock.acquire", holder, ttl)
    }
    fn refresh_compression_lock(&self, sid: &str, holder: &str, ttl: f64) -> Result<bool, String> {
        self.lease_op(sid, "compression.lock.renew", holder, ttl)
    }
    fn release_compression_lock(&self, sid: &str, holder: &str) -> Result<(), String> {
        // Cleanup may target a predecessor after a child-session adoption.
        self.lock()?
            .apply("compression.cleanup", json!({"target":sid,"holder":holder}))
            .map(drop)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TimeoutReport {
    pub idle_seconds: f64,
    pub waited: f64,
    pub since_progress: f64,
    pub total_ceiling: f64,
    pub total_exhausted: bool,
    pub progress_observed: bool,
}

pub type CompressionResult = Result<(Vec<Value>, String), String>;

/// Implementations must admit durable mutations through the supplied fence.
/// Each attempt receives its own history snapshot, including overflow recovery.
pub trait CompressionWorker: Send + Sync + 'static {
    fn run(
        &self,
        fence: Arc<CompressionCommitFence>,
        history: Vec<Value>,
        system: &str,
        same_turn_fallback_recovery: bool,
    ) -> CompressionResult;
    fn cached_prompt(&self) -> Option<String> {
        None
    }
    fn rebuild_prompt(&self, system: &str) -> Result<String, String> {
        Ok(system.into())
    }
    fn report_timeout(&self, _report: TimeoutReport) {}
    fn report_commit_overrun(&self, _waited: f64, _ceiling: f64) {}
    fn rebind_session_context(&self) {}
    fn forget_token_memo(&self, _before: &[Value], _after: &[Value]) {}
}

#[derive(Default)]
pub struct CompressionFacade {
    active: Mutex<Vec<Arc<CompressionCommitFence>>>,
}

struct Registration<'a> {
    facade: &'a CompressionFacade,
    fence: Arc<CompressionCommitFence>,
}
impl Drop for Registration<'_> {
    fn drop(&mut self) {
        let mut active = self.facade.active.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = active.iter().rposition(|f| Arc::ptr_eq(f, &self.fence)) {
            active.remove(i);
        }
    }
}

impl CompressionFacade {
    pub fn active_fence(&self) -> Option<Arc<CompressionCommitFence>> {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last()
            .cloned()
    }
    fn register(&self, fence: Arc<CompressionCommitFence>) -> Registration<'_> {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(fence.clone());
        Registration {
            facade: self,
            fence,
        }
    }

    /// A caller-supplied fence means the caller already owns the time budget.
    pub fn compress_context(
        &self,
        worker: Arc<dyn CompressionWorker>,
        messages: &mut [Value],
        session_messages: Option<&mut [Value]>,
        system: &str,
        options: CompressionOptions<'_>,
    ) -> CompressionResult {
        let (mut idle, mut total) = resolve_context_compression_timeouts(options.config);
        let hard = resolve_context_compression_hard_ceiling(options.config);
        let end = (hard > 0.).then(|| monotonic_seconds() + hard);
        if idle <= 0. && end.is_some() {
            idle = hard;
            total = hard;
        }
        let direct = options.fence.is_some() || idle <= 0.;
        let result = if direct {
            let fence = match options.fence {
                Some(f) => f,
                None => Arc::new(CompressionCommitFence::new(None)?),
            };
            let _registered = self.register(fence.clone());
            compression_deadline_scope(Some(fence.clone()), || {
                worker.run(fence, messages.to_vec(), system, false)
            })
        } else {
            let mut recovery = false;
            loop {
                let fence = Arc::new(CompressionCommitFence::new(Some(total))?);
                fence.cap_deadline_monotonic(end);
                let _registered = self.register(fence.clone());
                let outcome = run_attempt(
                    worker.clone(),
                    messages,
                    system,
                    fence,
                    Attempt {
                        idle,
                        total,
                        end,
                        recovery,
                    },
                )?;
                match outcome {
                    AttemptOutcome::Finished(result) => break result,
                    AttemptOutcome::Timeout(report) => {
                        worker.report_timeout(report);
                        if options.request_exceeds_window
                            && !recovery
                            && end.is_none_or(|t| monotonic_seconds() < t)
                        {
                            recovery = true;
                            continue;
                        }
                        let prompt = worker
                            .cached_prompt()
                            .filter(|s| !s.is_empty())
                            .or_else(|| worker.rebuild_prompt(system).ok())
                            .unwrap_or_else(|| system.to_owned());
                        break Ok((messages.to_vec(), prompt));
                    }
                }
            }
        }?;
        sync_persisted_markers(messages, &result.0);
        if let Some(rows) = session_messages {
            sync_persisted_markers(rows, &result.0);
        }
        if &*messages != result.0.as_slice() {
            worker.forget_token_memo(messages, &result.0);
        }
        worker.rebind_session_context();
        Ok(result)
    }
}

pub struct CompressionOptions<'a> {
    /// The profile's compression section.
    pub config: &'a Value,
    pub fence: Option<Arc<CompressionCommitFence>>,
    pub request_exceeds_window: bool,
}

struct Attempt {
    idle: f64,
    total: f64,
    end: Option<f64>,
    recovery: bool,
}
enum AttemptOutcome {
    Finished(CompressionResult),
    Timeout(TimeoutReport),
}

fn run_attempt(
    worker: Arc<dyn CompressionWorker>,
    messages: &[Value],
    system: &str,
    fence: Arc<CompressionCommitFence>,
    attempt: Attempt,
) -> Result<AttemptOutcome, String> {
    let (send, receive) = mpsc::channel();
    let work = worker.clone();
    let snapshot = messages.to_vec();
    let prompt = system.to_owned();
    let attached = fence.clone();
    let started = monotonic_seconds();
    let recovery = attempt.recovery;
    std::thread::Builder::new()
        .name("compaction".into())
        .spawn(move || {
            struct Finish(Arc<CompressionCommitFence>);
            impl Drop for Finish {
                fn drop(&mut self) {
                    self.0.allow_cancelled_lock_release();
                }
            }
            let finish = Finish(attached.clone());
            let result = compression_deadline_scope(Some(attached.clone()), || {
                work.run(attached.clone(), snapshot, &prompt, recovery)
            });
            drop(finish);
            let _ = send.send(result);
        })
        .map_err(|e| e.to_string())?;
    let mut warned = false;
    loop {
        match receive.recv_timeout(Duration::from_millis(25)) {
            Ok(result) => return Ok(AttemptOutcome::Finished(result)),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("compression worker stopped".into())
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let now = monotonic_seconds();
        let waited = now - started;
        let idle = fence.seconds_since_progress();
        let exhausted = fence.deadline_exceeded() || attempt.end.is_some_and(|t| now >= t);
        if !exhausted && idle < attempt.idle {
            continue;
        }
        if fence.try_cancel_before_commit() == Some(true) {
            fence.release_cancelled_compression_lock();
            return Ok(AttemptOutcome::Timeout(TimeoutReport {
                idle_seconds: attempt.idle,
                waited,
                since_progress: idle,
                total_ceiling: attempt.total,
                total_exhausted: exhausted,
                progress_observed: fence.progress_observed(),
            }));
        }
        // A commit already admitted cannot be raced by a retry.
        if !warned && exhausted {
            warned = true;
            worker.report_commit_overrun(waited, attempt.total);
        }
    }
}

crate::native::inputs::fields! {
    Message {
        db_row_snapshot ["_db_row_snapshot"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        worker_assignment,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Scope {
        epoch,
    }
}

crate::native::inputs::required! {
    Assignment {
        parent,
        session_id,
    }
    Result {
        annotations,
        count,
        value,
    }
    Scope {
        session_id,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_system_prompt ["system_prompt"],
    }
}
