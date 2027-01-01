use super::messages::{append_batch, read_resume};
use crate::{todo::TodoStore, Agent};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

pub(crate) const APP_ID: i64 = 0x414d4154;
pub(crate) struct Store {
    db: Connection,
    id: String,
    revision: i64,
    saved: usize,
    physical: usize,
    pub phase: String,
}

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

impl Store {
    pub(crate) fn session_id(&self) -> &str {
        &self.id
    }
    pub(crate) fn has_metadata(&self, key: &str) -> Result<bool, String> {
        crate::persistence::core::io_guard::check_storage_io("read session metadata")?;
        crate::persistence::sqlite::housekeeping::state_meta::get(&self.db, key)
            .map(|s| s.is_some())
            .map_err(err)
    }
    /// Serialize metadata transitions with the owner's revision and retirement checks.
    pub(crate) fn update_metadata<T>(
        &mut self,
        key: &str,
        update: impl FnOnce(&str, Option<&str>) -> Result<(T, Option<String>), String>,
    ) -> Result<T, String> {
        use crate::persistence::sqlite::housekeeping::state_meta;
        crate::persistence::core::io_guard::check_storage_io("update session metadata")?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        ensure_not_rotated(&tx, &self.id)?;
        let current: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND revision=?2 AND archived=0)",
                params![self.id, self.revision],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !current {
            return Err("session changed concurrently".into());
        }
        let old = state_meta::get(&tx, key).map_err(err)?;
        let (result, value) = update(&self.id, old.as_deref())?;
        if let Some(text) = value {
            state_meta::set(&tx, key, &text).map_err(err)?
        }
        tx.commit().map_err(err)?;
        Ok(result)
    }

    pub fn open(
        path: &Path,
        id: &str,
        create: bool,
        limit: usize,
    ) -> Result<(Self, Agent), String> {
        if id.trim().is_empty() || path.as_os_str().is_empty() || path == Path::new(":memory:") {
            return Err("expected database file and nonempty session ID".into());
        }
        let mut db = connect(path, create)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        ensure_not_rotated(&tx, id)?;
        if create {
            // Only starting a conversation may recover an automatic archive.
            // Failed history validation rolls this change back.
            tx.execute(
                "UPDATE sessions SET archived=0,revision=revision+1,
                updated_at=CAST(strftime('%s','now') AS INTEGER) WHERE id=?1 AND archived=2",
                [id],
            )
            .map_err(err)?;
            tx.execute(
                "INSERT OR IGNORE INTO sessions(id,revision,phase,row_count,todos) VALUES(?1,0,'new',0,?2)",
                params![id, r#"{"revision":0,"todos":[]}"#],
            )
            .map_err(err)?;
        }
        let (revision, phase, saved, snapshot): (i64, String, usize, String) = tx
            .query_row(
                "SELECT revision,phase,row_count,todos FROM sessions WHERE id=?1 AND archived=0",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?
            .ok_or("session not found or archived")?;
        let usage = Self::load_usage(&tx, id)?;
        let history = read_resume(&tx, id, saved, limit)?;
        let todos = TodoStore::restore(
            &serde_json::from_str(&snapshot).map_err(|_| "invalid task snapshot")?,
        )?;
        tx.commit().map_err(err)?;
        Ok((
            Self {
                db,
                id: id.into(),
                revision,
                saved: history.len(),
                physical: saved,
                phase,
            },
            Agent {
                usage,
                history,
                todos,
                ..Agent::default()
            },
        ))
    }

    fn load_usage(
        db: &Connection,
        id: &str,
    ) -> Result<crate::agent::turn_usage::SessionUsage, String> {
        use crate::agent::{turn_usage::SessionUsage, usage_pricing::CanonicalUsage};
        use crate::persistence::conversation::usage::TokenCounts;
        let (calls,tokens,cost,status) = db.query_row(
            "SELECT api_call_count,input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,reasoning_tokens,coalesce(estimated_cost_usd,0),cost_status
             FROM sessions WHERE id=?1", [id],|row| Ok((row.get::<_,u64>(0)?,TokenCounts {
                input_tokens:row.get(1)?,output_tokens:row.get(2)?,cache_read_tokens:row.get(3)?,
                cache_write_tokens:row.get(4)?,reasoning_tokens:row.get(5)?,
            },row.get::<_,f64>(6)?,row.get::<_,Option<String>>(7)?))
        ).map_err(err)?;
        // The store keeps the upstream status, not a count: an estimate restores as one priced call.
        let priced = u64::from(status.as_deref() == Some("estimated"));
        tokens.validate()?;
        if !cost.is_finite() || cost < 0. {
            return Err("invalid stored cost estimate".into());
        }
        let mut usage = SessionUsage {
            session_api_calls: calls,
            estimated_cost_usd: cost,
            priced_api_calls: priced,
            ..Default::default()
        };
        usage.add_session_usage(&CanonicalUsage {
            tokens,
            ..Default::default()
        });
        Ok(usage)
    }

    /// Book even a response that will never be appended to the transcript.
    /// Never recreate a deleted session or charge a stale turn to a new owner.
    pub(crate) fn record_usage(
        &mut self,
        delta: &crate::persistence::conversation::usage::UsageDelta,
        model: &str,
        amount: Option<f64>,
    ) -> Result<(), String> {
        crate::persistence::core::io_guard::check_storage_io("record response usage")?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        ensure_not_rotated(&tx, &self.id)?;
        let current: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND revision=?2 AND archived=0)",
                params![self.id, self.revision],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !current {
            return Err("session changed concurrently".into());
        }
        super::_store::usage::update_token_counts(&tx, &self.id, delta, Some(model), false, false)
            .map_err(err)?;
        if let Some(amount) = amount {
            super::_store::usage::add_response_cost(&tx, &self.id, model, amount).map_err(err)?;
        }
        // SQLite promotes overflowing integer sums to REAL. Roll back the
        // whole receipt rather than leave a session that cannot be reopened.
        Self::load_usage(&tx, &self.id)?;
        tx.commit().map_err(err)
    }

    /// Commit the dispatch claim after approval but before entering the handler.
    /// This is evidence of intent, never evidence that a side effect completed.
    pub(crate) fn record_dispatch(
        &mut self,
        seq: usize,
        slot: usize,
        call: &serde_json::Value,
    ) -> Result<(), String> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let body:String=tx.query_row("SELECT m.body FROM messages m JOIN sessions s ON s.id=m.session_id
        WHERE s.id=?1 AND s.archived=0 AND s.phase='calling' AND s.revision=?2 AND m.seq=?3 AND s.row_count=?4",
        params![self.id,self.revision,seq,seq+1+slot],|r|r.get(0)).map_err(err)?;
        let msg: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        if msg["role"] != "assistant" || msg["tool_calls"].get(slot) != Some(call) {
            return Err("tool request no longer matches transcript".into());
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS tool_dispatch_attempts(
          session_id TEXT NOT NULL,seq INTEGER NOT NULL,slot INTEGER NOT NULL,call_id TEXT NOT NULL,
          PRIMARY KEY(session_id,seq,slot),UNIQUE(session_id,seq,call_id),
          FOREIGN KEY(session_id,seq) REFERENCES messages(session_id,seq) ON DELETE CASCADE);",
        )
        .map_err(err)?;
        tx.execute(
            "INSERT INTO tool_dispatch_attempts(session_id,seq,slot,call_id) VALUES(?1,?2,?3,?4)",
            params![
                self.id,
                seq,
                slot,
                crate::session_rules::turns::coalesce_tool_call_id(call)
            ],
        )
        .map_err(err)?;
        tx.commit().map_err(err)
    }

    /// Compare-and-swap protects against concurrent resume and stale writers.
    pub fn flush(&mut self, agent: &Agent, phase: &str) -> Result<(), String> {
        crate::persistence::core::io_guard::check_storage_io("flush session")?;
        let rows = agent.history.get(self.saved..).ok_or("history shortened")?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        ensure_not_rotated(&tx, &self.id)?;
        let changed=tx.execute("UPDATE sessions SET revision=revision+1,updated_at=CAST(strftime('%s','now') AS INTEGER),phase=?1,row_count=?2,todos=?3 WHERE id=?4 AND revision=?5",
            params![phase,self.physical+rows.len(),agent.todos.snapshot().to_string(),self.id,self.revision]).map_err(err)?;
        if changed != 1 {
            return Err("session changed concurrently".into());
        }
        append_batch(&tx, &self.id, self.physical, rows)?;
        tx.commit().map_err(err)?;
        self.physical += rows.len();
        self.saved = agent.history.len();
        self.revision += 1;
        self.phase = phase.into();
        Ok(())
    }
}

pub(crate) fn connect(path: &Path, create: bool) -> Result<Connection, String> {
    crate::persistence::core::io_guard::check_storage_io("open database")?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create {
        use std::fs::OpenOptions;
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(path) {
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    let path = crate::amateras_constants::resolve_parent(path)?;
    let mut db = Connection::open_with_flags(path, flags).map_err(err)?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")
        .map_err(err)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let app: i64 = tx
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .map_err(err)?;
    let version: i64 = tx
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(err)?;
    if app == 0
        && version == 0
        && create
        && tx
            .query_row("SELECT count(*) FROM sqlite_master", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(err)?
            == 0
    {
        tx.pragma_update(None, "application_id", APP_ID)
            .map_err(err)?;
        tx.execute_batch("PRAGMA user_version=1;
                CREATE TABLE sessions(id TEXT PRIMARY KEY, revision INTEGER NOT NULL, phase TEXT NOT NULL,
                   row_count INTEGER NOT NULL, todos TEXT NOT NULL);
                CREATE TABLE messages(session_id TEXT NOT NULL REFERENCES sessions(id), seq INTEGER NOT NULL,
                   body TEXT NOT NULL, PRIMARY KEY(session_id,seq));").map_err(err)?;
    } else if app != APP_ID || !(1..=3).contains(&version) {
        return Err("unsupported Amateras session database".into());
    }

    if version < 2 {
        tx.execute_batch(
            "ALTER TABLE sessions ADD COLUMN updated_at INTEGER;
                ALTER TABLE sessions ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
                PRAGMA user_version=2;",
        )
        .map_err(err)?;
    }
    if version < 3 {
        tx.execute_batch(
            "ALTER TABLE sessions ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
            CREATE TABLE state_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            PRAGMA user_version=3;",
        )
        .map_err(err)?;
    }
    // Read only those markers this database actually declares. Known upstream
    // feature names are not evidence that this reader implements them.
    use crate::{
        persistence::sqlite::housekeeping::state_meta, session_rules::state_compat as compat,
    };
    let writer = state_meta::get(&tx, compat::WRITER_KEY).map_err(err)?;
    let source = compat::parse_writer_record(writer.as_deref().map(str::as_bytes), Some(version));
    let markers = state_meta::list_prefix(&tx, compat::FEATURE_MARKER_PREFIX).map_err(err)?;
    let declared = compat::declared_features(markers.iter().map(|(k, _)| k.as_str()));
    let reader = compat::release_for(3, Default::default());
    compat::require_compatible(compat::assess_state_compatibility(
        &declared,
        source.as_ref(),
        &reader,
    ))
    .map_err(|_| compat::REFUSAL_REASON.to_owned())?;
    super::_store::turn_clock::ensure_turn_clock_schema(&tx).map_err(err)?;
    super::super::authority::admissions::ensure_admission_schema(&tx).map_err(err)?;
    super::super::authority::bindings::ensure_binding_schema(&tx).map_err(err)?;
    super::super::authority::runtime::ensure_runtime_schema(&tx).map_err(err)?;
    super::super::gateway::routing::ensure_routing_schema(&tx).map_err(err)?;
    super::super::gateway::_delivery_ledger::ensure_obligations_table(&tx).map_err(err)?;
    super::lineage::ensure_lineage_schema(&tx).map_err(err)?;
    super::_store::usage::ensure_usage_schema(&tx).map_err(err)?;
    super::_store::search::ensure_search_schema(&tx).map_err(err)?;
    super::_store::reply_hold_rows::backfill_reply_holds(&tx, 256).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(db)
}

pub fn set_pinned(path: &Path, id: &str, pinned: bool) -> Result<(), String> {
    let db = connect(path, false)?;
    // Pinning is independent of turn state. A writer never overwrites this field.
    let changed = db
        .execute(
            "UPDATE sessions SET pinned=?2 WHERE id=?1 AND archived=0",
            params![id, pinned],
        )
        .map_err(err)?;
    if changed != 1 {
        return Err("session not found or archived".into());
    }
    Ok(())
}

use super::_store::compression::{commit_in_place, CompressionStore};
use crate::agent::compaction::{
    guard::GuardSnapshot,
    session::{CompactionOutcome, CompactionReport},
};

fn ensure_not_rotated(tx: &rusqlite::Transaction<'_>, id: &str) -> Result<(), String> {
    let has_boundary: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name='end_reason')",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    if has_boundary
        && tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND end_reason='compression')",
                [id],
                |r| r.get::<_, bool>(0),
            )
            .map_err(err)?
    {
        return Err("session was rotated by compression; reopen its continuation".into());
    }
    Ok(())
}

impl Store {
    pub(crate) fn refresh_guard(
        &mut self,
        guard: &mut GuardSnapshot,
        mono: f64,
        wall: f64,
    ) -> Result<(), String> {
        let store = CompressionStore::new(&mut self.db).map_err(err)?;
        let row = store
            .get_compression_failure_cooldown_row(&self.id)
            .map_err(err)?
            .ok_or("session no longer exists")?;
        let hygiene = crate::agent::compaction::summary::is_hygiene_preagent_only_cooldown(
            row.error.as_deref(),
        );
        guard.summary_failure_cooldown_until = if hygiene {
            0.
        } else {
            row.until
                .filter(|t| *t > wall)
                .map_or(0., |t| mono + (t - wall))
        };
        guard.ineffective_count = store
            .get_compression_ineffective_count(&self.id)
            .map_err(err)?;
        guard.anti_thrash_recovery_deadline = store
            .get_compression_recovery_deadline(&self.id)
            .map_err(err)?;
        Ok(())
    }

    pub(crate) fn persist_guard_decision(&self, guard: &GuardSnapshot) -> Result<(), String> {
        self.db.execute("UPDATE sessions SET compression_recovery_deadline=NULLIF(?1,0),compression_ineffective_count=?2 WHERE id=?3 AND revision=?4 AND NOT EXISTS(SELECT 1 FROM compression_locks WHERE session_id=?3)",params![guard.anti_thrash_recovery_deadline,guard.ineffective_count,self.id,self.revision]).map_err(err)?;
        Ok(())
    }
    pub(crate) fn compact(
        &mut self,
        before: &[serde_json::Value],
        run: impl FnOnce() -> CompactionReport,
    ) -> Result<Option<CompactionReport>, String> {
        let holder: String = self
            .db
            .query_row(
                "SELECT 'pid='||?1||':nonce='||hex(randomblob(16))",
                [std::process::id()],
                |row| row.get(0),
            )
            .map_err(err)?;
        let acquired=self.db.execute("INSERT INTO compression_locks(session_id,holder,acquired_at,expires_at)
      SELECT id,?1,CAST(strftime('%s','now') AS INTEGER),CAST(strftime('%s','now') AS INTEGER)+600 FROM sessions WHERE id=?2 AND revision=?3 AND archived=0 AND end_reason IS NULL
      ON CONFLICT(session_id) DO UPDATE SET holder=excluded.holder,acquired_at=excluded.acquired_at,expires_at=excluded.expires_at
      WHERE compression_locks.expires_at<excluded.acquired_at",params![holder,self.id,self.revision]).map_err(err)?;
        if acquired == 0 {
            return Ok(None);
        }
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        let result = (|| {
            let report = outcome.map_err(|_| "compression was interrupted")?;
            if report.changed() {
                let revision = commit_in_place(
                    &mut self.db,
                    &self.id,
                    self.revision,
                    &holder,
                    before,
                    &report.messages,
                )?;
                self.saved = report.messages.len();
                self.revision = revision;
            }
            // A late worker cannot clear a successor's backoff. The transcript
            // has already committed, so never discard it for a diagnostic failure.
            let failed = matches!(
                report.outcome,
                CompactionOutcome::Aborted | CompactionOutcome::Fallback
            );
            let changed = report.changed();
            let ineffective = matches!(
                report.outcome,
                CompactionOutcome::Nothing | CompactionOutcome::Grew
            );
            let saved=self.db.execute("UPDATE sessions SET
         compression_ineffective_count=CASE WHEN ?1 THEN 0 WHEN ?2 THEN compression_ineffective_count+1 ELSE compression_ineffective_count END,
         compression_recovery_deadline=CASE WHEN ?1 THEN NULL ELSE compression_recovery_deadline END,
         compression_failure_cooldown_until=CASE WHEN ?3 THEN MAX(COALESCE(compression_failure_cooldown_until,0),CAST(strftime('%s','now') AS INTEGER)+600) WHEN ?1 THEN NULL ELSE compression_failure_cooldown_until END,
         compression_failure_error=CASE WHEN ?3 THEN 'compression failed' WHEN ?1 THEN NULL ELSE compression_failure_error END
         WHERE id=?4 AND revision=?5 AND EXISTS(SELECT 1 FROM compression_locks WHERE session_id=?4 AND holder=?6)",
         params![changed,ineffective,failed,self.id,self.revision,holder]);
            if !changed {
                saved.map_err(err)?;
            }
            Ok(Some(report))
        })();
        let released = self.db.execute(
            "DELETE FROM compression_locks WHERE session_id=?1 AND holder=?2",
            params![self.id, holder],
        );
        if released.is_err() {
            eprintln!("compression lock cleanup deferred to lease expiry");
        }
        result
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct DbPathRef {
        db_path: std::path::PathBuf,
    }
}

crate::native::patterns::compiled!(
    TITLE_HELD_PATTERN,
    r#"(?s)\A(?:Title '(?P<title>.*)' is already in use by session (?P<holder>.+))\z"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        actual_cost_usd,
        api_call_count => 0,
        archived,
        auto_archived,
        chat_id,
        chat_type,
        compression_failure_cooldown_until,
        compression_failure_error,
        compression_fallback_streak || 0,
        compression_ineffective_count || 0,
        compression_overload_streak || 0,
        compression_recovery_deadline,
        continuation_kind,
        cost_source,
        cost_status,
        created_source,
        cron_execution_id,
        cwd,
        display_name,
        end_reason,
        ended_at,
        estimated_cost_usd,
        expiry_finalized,
        first_branch_message || null,
        fork_after_row_id,
        git_branch,
        git_metadata_generation || 0,
        git_repo_root,
        handoff_error,
        handoff_platform,
        handoff_state,
        hidden,
        last_active,
        last_activity_at,
        last_activity_description,
        last_activity_provenance,
        last_read_at,
        lineage_ids ["_lineage_ids"],
        lineage_root_id ["_lineage_root_id"],
        message_count => 0,
        model,
        model_config,
        origin_json,
        parent_session_id,
        pinned,
        preview || "",
        pricing_version,
        profile_name,
        project_id,
        prompt_cache_clock,
        rewind_count || 0,
        runtime_generation || 0,
        runtime_revision || 0,
        source || "",
        started_at,
        system_prompt,
        system_prompt_hash,
        thread_id,
        title,
        title_source,
        tool_call_count => 0,
        tool_names,
        transcript_revision || 0,
        transport_profile,
        turn_started_at,
        unread,
        user_id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Outcome {
        step,
        was_active => false,
    }
}

crate::native::inputs::required! {
    Canonical {
        archived,
        id,
        user_id,
    }
    Chat {
        title,
    }
    Current {
        facts,
    }
    Fields {
        canonical_session,
        id,
        last_active,
        last_session,
        message_count,
        preview,
        resolved_id,
        root_title,
        started_at,
        title,
        worker_session,
    }
    Found {
        cron_execution_id,
        cron_job_id,
    }
    Held {
        holder,
        title,
    }
    Latest {
        id,
    }
    Outcome {
        step,
    }
    Root {
        end_reason,
        id,
        title,
    }
    Row {
        admission_id,
        archived,
        content,
        cron_job_id,
        cwd,
        end_reason,
        ended_at,
        git_branch,
        git_repo_root,
        hidden,
        id,
        last_active,
        message_count,
        model,
        parent_session_id,
        pinned,
        profile_name,
        runtime_generation,
        runtime_revision,
        seq,
        sessions,
        source,
        started_at,
        status,
        target_ended_at,
        target_session_id,
        title,
        tool_call_count,
        unread,
    }
    Target {
        title,
    }
    Worker {
        id,
        last_active,
        source,
        title,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        fork_after_row_id ["_fork_after_row_id"],
    }
    Row {
        unread ["unread"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        branched_from ["_branched_from"],
        fork_after_row_id ["_fork_after_row_id"],
        reset_from ["_reset_from"],
    }
    Row {
        cache_read_tokens => 0,
        cache_write_tokens => 0,
        input_tokens => 0,
        output_tokens => 0,
        reasoning_tokens => 0,
        session_key,
    }
}

crate::native::inputs::assign! {
    Chat {
        set_title ["title"],
    }
    Fields {
        set_canonical_session ["canonical_session"],
        set_last_session ["last_session"],
        set_worker_session ["worker_session"],
    }
    Outcome {
        set_step ["step"],
        set_was_active ["was_active"],
    }
}

crate::native::inputs::checks! {
    Row {
        has_archived ["archived"] truthy,
        has_auto_archived ["auto_archived"] truthy,
        has_expiry_finalized ["expiry_finalized"] truthy,
        has_hidden ["hidden"] truthy,
        has_pinned ["pinned"] truthy,
        has_unread ["unread"] truthy,
    }
}

/// Roster polls use a read snapshot only. Never start the writable session
/// service, perform migrations or wait for a writer on this path.
pub mod roster {
    use super::super::_store::{
        local::local_lineage_owner, local_migration::LEGACY_PREFIX,
        model_config::compression_tip_on, sessions::INTERNAL_LISTING_SOURCES,
        sql_common::in_one_read, stored_reads::current_segments_on,
    };
    use super::{Connection, OpenFlags, OptionalExtension, Path, APP_ID};
    use rusqlite::{params, Result, Row};
    use serde_json::{json, Value};
    use std::time::Duration;

    struct Entry {
        id: String,
        title: String,
        source: String,
        started: f64,
        active: f64,
        count: i64,
        reason: String,
    }
    impl Entry {
        fn read(row: &Row<'_>) -> Result<Self> {
            Ok(Self {
                id: row.get(0)?,
                title: row.get(1)?,
                source: row.get::<_, String>(2)?.trim().to_ascii_lowercase(),
                started: row.get(3)?,
                active: row.get(4)?,
                count: row.get(5)?,
                reason: row.get(6)?,
            })
        }
        fn internal(&self) -> bool {
            INTERNAL_LISTING_SOURCES.contains(&self.source.as_str())
        }
    }
    const SELECT: &str = "SELECT id,coalesce(title,''),coalesce(source,''),coalesce(started_at,0),
        coalesce(last_activity_at,started_at,0),row_count,coalesce(end_reason,'')
        FROM sessions WHERE archived=0 AND (?1 IS NULL OR user_id=?1) AND trim(id)<>''";
    const LOCAL: &str = " AND (chat_id LIKE 'local-%' OR EXISTS(
        SELECT 1 FROM state_meta WHERE key=?2 || sessions.chat_id))";

    fn by_id(db: &Connection, reader: Option<&str>, id: &str) -> Result<Option<Entry>> {
        db.query_row(
            &format!("{SELECT} AND id=?2"),
            params![reader, id],
            Entry::read,
        )
        .optional()
        .map(|row| row.filter(|e| !e.internal()))
    }

    fn preview(db: &Connection, id: &str) -> Result<String> {
        use super::super::_store::uid_projection::flag;
        use crate::agent::compaction::ui::display::project_compaction_message_for_display;
        let mut stmt = db.prepare(
            "SELECT body FROM messages
            WHERE session_id=? AND json_valid(body) AND coalesce(json_extract(body,'$.active'),1)=1
            AND json_extract(body,'$.role') IN ('assistant','user')
            AND json_type(body,'$.content')='text' ORDER BY seq DESC",
        )?;
        let mut records = stmt.query([id])?;
        let mut compact = String::new();
        while let Some(record) = records.next()? {
            let Ok(row) = serde_json::from_str::<Value>(&record.get::<_, String>(0)?) else {
                continue;
            };
            if row["display_kind"] == "hidden"
                || flag(&row["display_metadata"]["model_only"])
                || flag(&row["display_metadata"]["compaction_inflight_task_restatement"])
                || row["content"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("[STILL IN PROGRESS"))
            {
                continue;
            }
            let Some(shown) = project_compaction_message_for_display(&row) else {
                continue;
            };
            let Some(text) = shown["content"].as_str() else {
                continue;
            };
            compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !compact.is_empty() {
                break;
            }
        }
        let mut chars = compact.chars();
        let mut excerpt: String = chars.by_ref().take(80).collect();
        if chars.next().is_some() {
            excerpt.push_str("...");
        }
        Ok(excerpt)
    }

    fn summary(
        db: &Connection,
        reader: Option<&str>,
        root: &Entry,
        canonical: bool,
    ) -> Result<Option<Value>> {
        let tip = if canonical {
            current_segments_on(db, std::slice::from_ref(&root.id))?
                .remove(&root.id)
                .unwrap_or_else(|| root.id.clone())
        } else {
            compression_tip_on(db, &root.id)?
        };
        // Recheck the resolved segment too, even for a local receipt.
        let Some(target) = by_id(db, reader, &tip)? else {
            return Ok(None);
        };
        let title = if canonical && root.reason != "compression" {
            &root.title
        } else {
            &target.title
        };
        let mut value = json!({"id":root.id,"title":title,"preview":preview(db,&tip)?,
            "started_at":target.started,"last_active":target.active,"message_count":target.count.max(0)});
        if let Ok(count) = super::super::_store::messages::display_message_count(db, &tip) {
            value["live_message_count"] = json!(count);
        }
        value["resolved_id"] = json!(tip);
        value["root_title"] = json!(root.title);
        Ok(Some(value))
    }
    fn canonical(db: &Connection, reader: Option<&str>) -> Result<Option<Value>> {
        let named = db
            .query_row(
                &format!("{SELECT}{LOCAL} AND title='Bot Chat' LIMIT 1"),
                params![reader, LEGACY_PREFIX],
                Entry::read,
            )
            .optional()?;
        let Some(row) = named.filter(|r| !r.internal()) else {
            return Ok(None);
        };
        let owner = local_lineage_owner(db, &row.id)?;
        let Some(root) = by_id(db, reader, &owner)? else {
            return Ok(None);
        };
        summary(db, reader, &root, true)
    }

    /// None is reserved for a verified operator. Regular readers never see
    /// another owner's activity, including background workers.
    pub fn fields(db: &Connection, reader: Option<&str>) -> Result<Value> {
        if reader.is_some_and(|s| s.trim().is_empty()) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        in_one_read(db, |db| {
            let sources = serde_json::to_string(INTERNAL_LISTING_SOURCES).expect("static sources");
            let worker = "lower(trim(coalesce(source,''))) IN (SELECT value FROM json_each(?3))";
            let newest = " AND hidden=0 ORDER BY 5 DESC,4 DESC,id DESC LIMIT 1";
            let latest = db
                .query_row(
                    &format!("{SELECT}{LOCAL} AND NOT ({worker}){newest}"),
                    params![reader, LEGACY_PREFIX, sources],
                    Entry::read,
                )
                .optional()?;
            let worker = db
                .query_row(
                    &format!("{SELECT} AND {worker}{newest}"),
                    params![reader, rusqlite::types::Null, sources],
                    Entry::read,
                )
                .optional()?;
            let recent = match latest {
                Some(row) => summary(db, reader, &row, false)?,
                None => None,
            };
            Ok(
                json!({"last_session":recent,"canonical_session":canonical(db,reader)?,
                "worker_session":worker.map(|e|json!({"id":e.id,"source":e.source,"title":e.title,"last_active":e.active}))}),
            )
        })
    }

    pub fn read(path: &Path, reader: Option<&str>) -> Result<Value> {
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(Duration::ZERO)?;
        db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
        if db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? != APP_ID {
            return Err(rusqlite::Error::InvalidQuery);
        }
        fields(&db, reader)
    }
}
