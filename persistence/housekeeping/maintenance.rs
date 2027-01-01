//! Profile-bound session maintenance. Each operation owns its transaction.
use super::super::core::{
    canonical::canonical_dumps,
    errors::PersistenceError,
    identity::{JsonValue, SessionId},
};
use serde_json::{json, Map};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
pub type ExportedMessage = super::super::conversation::messages::TranscriptRow;
pub type Fingerprints = BTreeMap<String, SessionFingerprint>;
pub type Row = Map<String, JsonValue>;
pub type ProjectionDigest = (Vec<String>, [u8; 16]);
pub type MaintenanceResult<T> = Result<T, PersistenceError>;
pub const ORPHAN_REAP_END_REASON: &str = "startup_orphan_reap";
pub const GHOST_SESSION_SOURCE: &str = "tui";
pub const GHOST_SESSION_MIN_AGE: Duration = Duration::from_secs(86400);
pub const STALE_OPEN_EMPTY_MIN_AGE: Duration = Duration::from_secs(86400);
pub const STALE_OPEN_EMPTY_SOURCES: &[&str] = &["cron", "kanban", "subagent", "tool", "recovered"];
pub const AUTO_PRUNE_STALE_OPEN_SOURCES: &[&str] = &[
    "cli",
    "cron",
    "kanban",
    "acp",
    "api_server",
    "subagent",
    "tool",
    "recovered",
];
pub const PRUNE_FILTER_NAMES: &[&str] = &[
    "archived",
    "branch_like",
    "chat_id",
    "chat_type",
    "cwd_prefix",
    "end_reason",
    "include_pinned",
    "last_active_after",
    "last_active_before",
    "lineage_tips_only",
    "max_cost",
    "max_messages",
    "max_tokens",
    "max_tool_calls",
    "min_cost",
    "min_messages",
    "min_tokens",
    "min_tool_calls",
    "model_like",
    "provider",
    "source",
    "started_after",
    "started_before",
    "title_like",
    "user_id",
];
pub const IMPORT_MAX_SESSIONS: usize = 500;
pub const IMPORT_MAX_MESSAGES_PER_SESSION: usize = 10000;
pub const IMPORT_MAX_TOTAL_MESSAGES: usize = 50000;
pub const IMPORT_MAX_SESSION_BYTES: usize = 5242880;
pub const IMPORT_MAX_TOTAL_BYTES: usize = 26214400;
pub const SESSION_PROJECTION_FIELDS: &[&str] = &[
    "id",
    "source",
    "session_key",
    "display_name",
    "model",
    "parent_session_id",
    "started_at",
    "ended_at",
    "end_reason",
    "message_count",
    "tool_call_count",
    "cwd",
    "git_branch",
    "git_repo_root",
    "title",
    "title_source",
    "profile_name",
    "archived",
    "pinned",
    "hidden",
    "last_read_at",
    "handoff_state",
    "project_id",
];
pub const SESSIONS_LIST_REVISION_KEY: &str = "sessions_list_revision";
pub const SESSIONS_LIST_REVISION_TRIGGERS: &[&str] = &[
    "sessions_list_revision_insert",
    "sessions_list_revision_delete",
    "sessions_list_revision_update",
];
pub const SESSION_CHANGE_JOURNAL: &str = "sessions_change_journal";
pub const SESSION_CHANGE_JOURNAL_ROWS: usize = 4096;
pub const SESSION_PLACEMENT_FIELDS: &[&str] = &[
    "archived",
    "cwd",
    "git_branch",
    "git_repo_root",
    "hidden",
    "parent_session_id",
    "project_id",
    "source",
];
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PruneCriteria {
    pub last_active_before: Option<f64>,
    pub last_active_after: Option<f64>,
    pub started_before: Option<f64>,
    pub started_after: Option<f64>,
    pub title_like: Option<String>,
    pub end_reason: Option<String>,
    pub cwd_prefix: Option<String>,
    pub min_messages: Option<i64>,
    pub max_messages: Option<i64>,
    pub model_like: Option<String>,
    pub provider: Option<String>,
    pub user_id: Option<String>,
    pub chat_id: Option<String>,
    pub chat_type: Option<String>,
    pub branch_like: Option<String>,
    pub min_tokens: Option<i64>,
    pub max_tokens: Option<i64>,
    pub min_cost: Option<f64>,
    pub max_cost: Option<f64>,
    pub min_tool_calls: Option<i64>,
    pub max_tool_calls: Option<i64>,
    pub archived: Option<bool>,
    pub include_pinned: bool,
    pub lineage_tips_only: bool,
    pub include_open: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PruneCandidate {
    pub session_id: SessionId,
    pub source: String,
    pub title: Option<String>,
    pub model: Option<String>,
    pub started_at: f64,
    pub last_active: Option<f64>,
    pub ended_at: Option<f64>,
    pub message_count: i64,
    pub archived: i64,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PruneResult {
    pub count: i64,
    pub deleted_ids: Vec<SessionId>,
    pub incomplete: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PruneReclaimEstimate {
    pub prunable: i64,
    pub total: i64,
    pub prunable_bytes: i64,
    pub total_bytes: Option<i64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionExportRow {
    pub id: SessionId,
    pub runtime_revision: i64,
    pub runtime_generation: i64,
    pub source: String,
    pub created_source: Option<String>,
    pub user_id: Option<String>,
    pub session_key: Option<String>,
    pub chat_id: Option<String>,
    pub chat_type: Option<String>,
    pub thread_id: Option<String>,
    pub display_name: Option<String>,
    pub origin_json: Option<String>,
    pub expiry_finalized: i64,
    pub model: Option<String>,
    pub model_config: Option<String>,
    pub system_prompt: Option<String>,
    pub system_prompt_hash: Option<String>,
    pub parent_session_id: Option<SessionId>,
    pub started_at: f64,
    pub ended_at: Option<f64>,
    pub end_reason: Option<String>,
    pub message_count: i64,
    pub tool_call_count: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub git_repo_root: Option<String>,
    pub git_metadata_generation: i64,
    pub billing_provider: Option<String>,
    pub billing_base_url: Option<String>,
    pub billing_mode: Option<String>,
    pub estimated_cost_usd: Option<f64>,
    pub actual_cost_usd: Option<f64>,
    pub cost_status: Option<String>,
    pub cost_source: Option<String>,
    pub pricing_version: Option<String>,
    pub title: Option<String>,
    pub title_source: Option<String>,
    pub last_activity_at: Option<f64>,
    pub last_activity_description: Option<String>,
    pub last_activity_provenance: Option<String>,
    pub turn_started_at: Option<f64>,
    pub api_call_count: i64,
    pub handoff_state: Option<String>,
    pub handoff_platform: Option<String>,
    pub handoff_error: Option<String>,
    pub compression_failure_cooldown_until: Option<f64>,
    pub compression_failure_error: Option<String>,
    pub compression_fallback_streak: i64,
    pub compression_ineffective_count: i64,
    pub compression_recovery_deadline: Option<f64>,
    pub compression_overload_streak: i64,
    pub profile_name: Option<String>,
    pub transport_profile: Option<String>,
    pub rewind_count: i64,
    pub archived: i64,
    pub auto_archived: i64,
    pub pinned: i64,
    pub hidden: i64,
    pub last_read_at: Option<f64>,
    pub tool_names: Option<String>,
    pub transcript_revision: i64,
    pub prompt_cache_clock: Option<String>,
    pub project_id: Option<String>,
    pub last_active: Option<f64>,
    pub reset_from: Option<SessionId>,
    pub branched_from: Option<SessionId>,
}
impl SessionExportRow {
    pub fn as_dict(&self) -> Row {
        let mut row = Map::new();
        row.insert("id".into(), json!(self.id.0));
        row.insert("runtime_revision".into(), json!(self.runtime_revision));
        row.insert("runtime_generation".into(), json!(self.runtime_generation));
        row.insert("source".into(), json!(self.source));
        row.insert("created_source".into(), json!(self.created_source));
        row.insert("user_id".into(), json!(self.user_id));
        row.insert("session_key".into(), json!(self.session_key));
        row.insert("chat_id".into(), json!(self.chat_id));
        row.insert("chat_type".into(), json!(self.chat_type));
        row.insert("thread_id".into(), json!(self.thread_id));
        row.insert("display_name".into(), json!(self.display_name));
        row.insert("origin_json".into(), json!(self.origin_json));
        row.insert("expiry_finalized".into(), json!(self.expiry_finalized));
        row.insert("model".into(), json!(self.model));
        row.insert("model_config".into(), json!(self.model_config));
        row.insert("system_prompt".into(), json!(self.system_prompt));
        row.insert("system_prompt_hash".into(), json!(self.system_prompt_hash));
        row.insert(
            "parent_session_id".into(),
            json!(self.parent_session_id.as_ref().map(|v| &v.0)),
        );
        row.insert("started_at".into(), json!(self.started_at));
        row.insert("ended_at".into(), json!(self.ended_at));
        row.insert("end_reason".into(), json!(self.end_reason));
        row.insert("message_count".into(), json!(self.message_count));
        row.insert("tool_call_count".into(), json!(self.tool_call_count));
        row.insert("input_tokens".into(), json!(self.input_tokens));
        row.insert("output_tokens".into(), json!(self.output_tokens));
        row.insert("cache_read_tokens".into(), json!(self.cache_read_tokens));
        row.insert("cache_write_tokens".into(), json!(self.cache_write_tokens));
        row.insert("reasoning_tokens".into(), json!(self.reasoning_tokens));
        row.insert("cwd".into(), json!(self.cwd));
        row.insert("git_branch".into(), json!(self.git_branch));
        row.insert("git_repo_root".into(), json!(self.git_repo_root));
        row.insert(
            "git_metadata_generation".into(),
            json!(self.git_metadata_generation),
        );
        row.insert("billing_provider".into(), json!(self.billing_provider));
        row.insert("billing_base_url".into(), json!(self.billing_base_url));
        row.insert("billing_mode".into(), json!(self.billing_mode));
        row.insert("estimated_cost_usd".into(), json!(self.estimated_cost_usd));
        row.insert("actual_cost_usd".into(), json!(self.actual_cost_usd));
        row.insert("cost_status".into(), json!(self.cost_status));
        row.insert("cost_source".into(), json!(self.cost_source));
        row.insert("pricing_version".into(), json!(self.pricing_version));
        row.insert("title".into(), json!(self.title));
        row.insert("title_source".into(), json!(self.title_source));
        row.insert("last_activity_at".into(), json!(self.last_activity_at));
        row.insert(
            "last_activity_description".into(),
            json!(self.last_activity_description),
        );
        row.insert(
            "last_activity_provenance".into(),
            json!(self.last_activity_provenance),
        );
        row.insert("turn_started_at".into(), json!(self.turn_started_at));
        row.insert("api_call_count".into(), json!(self.api_call_count));
        row.insert("handoff_state".into(), json!(self.handoff_state));
        row.insert("handoff_platform".into(), json!(self.handoff_platform));
        row.insert("handoff_error".into(), json!(self.handoff_error));
        row.insert(
            "compression_failure_cooldown_until".into(),
            json!(self.compression_failure_cooldown_until),
        );
        row.insert(
            "compression_failure_error".into(),
            json!(self.compression_failure_error),
        );
        row.insert(
            "compression_fallback_streak".into(),
            json!(self.compression_fallback_streak),
        );
        row.insert(
            "compression_ineffective_count".into(),
            json!(self.compression_ineffective_count),
        );
        row.insert(
            "compression_recovery_deadline".into(),
            json!(self.compression_recovery_deadline),
        );
        row.insert(
            "compression_overload_streak".into(),
            json!(self.compression_overload_streak),
        );
        row.insert("profile_name".into(), json!(self.profile_name));
        row.insert("transport_profile".into(), json!(self.transport_profile));
        row.insert("rewind_count".into(), json!(self.rewind_count));
        row.insert("archived".into(), json!(self.archived));
        row.insert("auto_archived".into(), json!(self.auto_archived));
        row.insert("pinned".into(), json!(self.pinned));
        row.insert("hidden".into(), json!(self.hidden));
        row.insert("last_read_at".into(), json!(self.last_read_at));
        row.insert("tool_names".into(), json!(self.tool_names));
        row.insert(
            "transcript_revision".into(),
            json!(self.transcript_revision),
        );
        row.insert("prompt_cache_clock".into(), json!(self.prompt_cache_clock));
        row.insert("project_id".into(), json!(self.project_id));
        if let Some(t) = self.last_active {
            row.insert("last_active".into(), json!(t));
        }
        if let Some(s) = &self.reset_from {
            row.insert("_reset_from".into(), json!(s.0));
        }
        if let Some(s) = &self.branched_from {
            row.insert("_branched_from".into(), json!(s.0));
        }
        row
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionExport {
    pub session: SessionExportRow,
    pub messages: Vec<ExportedMessage>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionLineageExport {
    pub segments: Vec<SessionExport>,
    pub lineage_session_ids: Vec<SessionId>,
    pub message_count: i64,
    pub messages: Vec<ExportedMessage>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ForeignOrigin {
    tool: String,
    path: String,
    foreign_session_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ForeignTurn {
    role: String,
    content: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ForeignImportResult {
    pub session_id: SessionId,
    pub already_imported: bool,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ImportResult {
    pub ok: bool,
    pub imported: i64,
    pub skipped: i64,
    pub detached: i64,
    pub imported_ids: Vec<SessionId>,
    pub skipped_ids: Vec<SessionId>,
    pub errors: Vec<JsonValue>,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TreeServeFacts {
    pub served: bool,
    pub chat_ids: BTreeSet<String>,
}

impl ForeignOrigin {
    pub fn new(
        tool: &str,
        path: &str,
        foreign_session_id: Option<String>,
    ) -> Result<Self, &'static str> {
        if tool.is_empty() {
            return Err("ForeignOrigin.tool must be non-empty");
        }
        if path.is_empty() {
            return Err("ForeignOrigin.path must be non-empty");
        }
        Ok(Self {
            tool: tool.into(),
            path: path.into(),
            foreign_session_id,
        })
    }
    pub fn tool(&self) -> &str {
        &self.tool
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn foreign_session_id(&self) -> Option<&str> {
        self.foreign_session_id.as_deref()
    }
    pub fn as_dict(&self) -> Row {
        Row::from_iter([
            ("tool".into(), json!(self.tool)),
            ("path".into(), json!(self.path)),
            ("foreign_session_id".into(), json!(self.foreign_session_id)),
        ])
    }
}

impl ForeignTurn {
    pub fn new(role: &str, content: &str) -> Result<Self, &'static str> {
        if role.is_empty() {
            return Err("ForeignTurn.role must be non-empty");
        }
        Ok(Self {
            role: role.into(),
            content: content.into(),
        })
    }
    pub fn role(&self) -> &str {
        &self.role
    }
    pub fn content(&self) -> &str {
        &self.content
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFingerprint {
    pub content: [u8; 12],
    pub placement: [u8; 12],
    pub end_reason: String,
    pub parent_session_id: String,
    pub source: String,
    pub is_branch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionChangeWindow {
    pub rows: Fingerprints,
    pub outside: Option<Fingerprints>,
    pub overflow: bool,
    pub revision: Option<i64>,
    pub touched: Option<BTreeSet<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrphanSweep<'a> {
    pub max_idle_seconds: f64,
    pub sources: &'a [&'a str],
    pub exclude_ids: &'a [&'a str],
    pub exclude_pinned: bool,
    pub heartbeat_staleness_seconds: Option<f64>,
    pub heartbeat_ownership_grace_seconds: Option<f64>,
    pub respect_gateway_heartbeats: bool,
}
impl OrphanSweep<'_> {
    pub fn new(max_idle_seconds: f64) -> Self {
        Self {
            max_idle_seconds,
            sources: &["tui", "desktop", "subagent"],
            exclude_ids: &[],
            exclude_pinned: false,
            heartbeat_staleness_seconds: None,
            heartbeat_ownership_grace_seconds: None,
            respect_gateway_heartbeats: true,
        }
    }
}

pub trait SessionMaintenance {
    /// Refuse include_open. Retire deleted IDs, detach children, and keep
    /// compression ancestors needed by surviving segments.
    fn prune_sessions(
        &mut self,
        older_than_days: Option<f64>,
        source: Option<&str>,
        criteria: &PruneCriteria,
        exclude_active_write_guards: bool,
        media_root: &str,
    ) -> MaintenanceResult<PruneResult>;
    fn prune_empty_ghost_sessions(&mut self, media_root: &str)
        -> MaintenanceResult<Vec<SessionId>>;
    fn prune_stale_open_empty_sessions(
        &mut self,
        media_root: &str,
    ) -> MaintenanceResult<Vec<SessionId>>;
    fn sweep_orphaned_sessions(
        &mut self,
        options: &OrphanSweep<'_>,
    ) -> MaintenanceResult<Vec<SessionId>>;
    fn compact_settled_results(&mut self) -> MaintenanceResult<u64>;
    fn auto_archive_lineage(&mut self, session_id: &SessionId) -> MaintenanceResult<bool>;
    fn import_foreign_history(
        &mut self,
        origin: &ForeignOrigin,
        messages: &[ForeignTurn],
        title: &str,
        cwd: Option<&str>,
        profile: &str,
    ) -> MaintenanceResult<ForeignImportResult>;
    fn register_backend_heartbeat(
        &mut self,
        backend_id: &str,
        pid: u32,
        started_at: f64,
        last_heartbeat: Option<f64>,
        profile: &str,
        host: &str,
    ) -> MaintenanceResult<()>;
    fn clear_backend_heartbeat(&mut self, backend_id: &str) -> MaintenanceResult<bool>;
    /// Refusing any entry leaves all sessions untouched.
    fn import_sessions(&mut self, sessions: &[Row]) -> MaintenanceResult<ImportResult>;
    fn list_prune_candidates(
        &self,
        older_than_days: Option<f64>,
        source: Option<&str>,
        criteria: &PruneCriteria,
        whole_lineages: bool,
    ) -> MaintenanceResult<Vec<PruneCandidate>>;
    fn count_prune_matches(
        &self,
        older_than_days: Option<f64>,
        source: Option<&str>,
        criteria: &PruneCriteria,
        pinned_only: bool,
    ) -> MaintenanceResult<u64>;
    fn count_open_prune_matches(
        &self,
        older_than_days: Option<f64>,
        source: Option<&str>,
        criteria: &PruneCriteria,
    ) -> MaintenanceResult<u64>;
    fn prune_reclaim_estimate(
        &self,
        older_than_days: Option<f64>,
        source: Option<&str>,
        criteria: &PruneCriteria,
        whole_lineages: bool,
        measure_total_bytes: bool,
    ) -> MaintenanceResult<PruneReclaimEstimate>;
    fn list_idle_archive_candidates(
        &self,
        idle_days: f64,
        exclude_pinned: bool,
    ) -> MaintenanceResult<Vec<SessionId>>;
    fn export_session(
        &self,
        session_id: &SessionId,
        include_compacted: bool,
        include_inactive: bool,
    ) -> MaintenanceResult<Option<SessionExport>>;
    fn export_session_lineage(
        &self,
        session_id: &SessionId,
        include_compacted: bool,
        include_inactive: bool,
    ) -> MaintenanceResult<Option<SessionLineageExport>>;
    fn export_all(
        &self,
        source: Option<&str>,
        include_compacted: bool,
        include_inactive: bool,
    ) -> MaintenanceResult<Vec<SessionExport>>;
    fn assert_export_safe(
        &self,
        session_id: &SessionId,
        max_messages: u64,
    ) -> MaintenanceResult<u64>;
    fn find_foreign_import(&self, origin: &ForeignOrigin) -> MaintenanceResult<Option<SessionId>>;
    fn session_projection_revision(
        &self,
        busy_timeout_s: f64,
    ) -> MaintenanceResult<Option<(i64, i64)>>;
    fn session_projection_digest(
        &self,
        busy_timeout_s: f64,
    ) -> MaintenanceResult<Option<ProjectionDigest>>;
    /// Read the window, journal and named sessions in one consistent snapshot.
    fn session_change_window(
        &self,
        max_rows: usize,
        named_ids: &[String],
        since_revision: Option<i64>,
        max_outside: usize,
        busy_timeout_s: f64,
    ) -> MaintenanceResult<Option<SessionChangeWindow>>;
    fn retained_tree_is_live(
        &self,
        worktree_path: &str,
        pending_only: bool,
    ) -> MaintenanceResult<bool>;
    fn tree_served_sessions(&self, worktree_path: &str) -> MaintenanceResult<TreeServeFacts>;
}

// RFC 7693 BLAKE2b, unkeyed with a 12-byte output. A truncated 64-byte
// digest would have a different parameter block and break change detection.
fn blake2b_96(input: &[u8]) -> [u8; 12] {
    const IV: [u64; 8] = [
        0x6a09e667f3bcc908,
        0xbb67ae8584caa73b,
        0x3c6ef372fe94f82b,
        0xa54ff53a5f1d36f1,
        0x510e527fade682d1,
        0x9b05688c2b3e6c1f,
        0x1f83d9abfb41bd6b,
        0x5be0cd19137e2179,
    ];
    const SIGMA: [[usize; 16]; 10] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
        [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
        [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
        [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
        [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
        [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
        [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
        [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
        [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
    ];
    fn mix(v: &mut [u64; 16], [a, b, c, d]: [usize; 4], x: u64, y: u64) {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    }
    let mut h = IV;
    h[0] ^= 0x0101000c;
    let mut offset = 0;
    loop {
        let mut block = [0u8; 128];
        let n = (input.len() - offset).min(128);
        block[..n].copy_from_slice(&input[offset..offset + n]);
        offset += n;
        let mut m = [0; 16];
        for (word, chunk) in m.iter_mut().zip(block.chunks(8)) {
            *word = u64::from_le_bytes(chunk.try_into().unwrap())
        }
        let mut v = [0; 16];
        v[..8].copy_from_slice(&h);
        v[8..].copy_from_slice(&IV);
        v[12] ^= offset as u64;
        if offset == input.len() {
            v[14] = !v[14]
        }
        for s in SIGMA.iter().cycle().take(12) {
            for i in 0..4 {
                mix(
                    &mut v,
                    [i, i + 4, i + 8, i + 12],
                    m[s[2 * i]],
                    m[s[2 * i + 1]],
                );
            }
            for i in 0..4 {
                mix(
                    &mut v,
                    [i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4],
                    m[s[8 + 2 * i]],
                    m[s[9 + 2 * i]],
                );
            }
        }
        for i in 0..8 {
            h[i] ^= v[i] ^ v[i + 8]
        }
        if offset == input.len() {
            break;
        }
    }
    let mut out = [0; 12];
    out[..8].copy_from_slice(&h[0].to_le_bytes());
    out[8..].copy_from_slice(&h[1].to_le_bytes()[..4]);
    out
}

// Stored projection values are SQLite scalars. Match Python tuple repr, including
// its one-item comma and the quote choice used when a title contains apostrophes.
fn scalar_repr(v: &JsonValue) -> Result<String, &'static str> {
    use std::fmt::Write;
    match v {
        JsonValue::Null => Ok("None".into()),
        JsonValue::Bool(b) => Ok(if *b { "True" } else { "False" }.into()),
        JsonValue::Number(_) => Ok(canonical_dumps(v)),
        JsonValue::String(s) => {
            let q = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut out = String::from(q);
            for c in s.chars() {
                match c {
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    _ if c == q || c == '\\' => {
                        out.push('\\');
                        out.push(c)
                    }
                    _ => {
                        let mut buf = [b'.'; 5];
                        let n = c.encode_utf8(&mut buf[1..]).len();
                        let code = c as u32;
                        if !c.is_control()
                            && std::str::from_utf8(&buf[..=n])
                                .unwrap()
                                .escape_debug()
                                .nth(3)
                                .is_none()
                        {
                            out.push(c)
                        } else if code < 256 {
                            write!(out, "\\x{code:02x}").unwrap()
                        } else if code <= 65535 {
                            write!(out, "\\u{code:04x}").unwrap()
                        } else {
                            write!(out, "\\U{code:08x}").unwrap()
                        }
                    }
                }
            }
            out.push(q);
            Ok(out)
        }
        _ => Err("expected scalar projection value"),
    }
}
fn digest_values(values: &[&str]) -> [u8; 12] {
    let comma = if values.len() == 1 { "," } else { "" };
    blake2b_96(format!("({}{comma})", values.join(", ")).as_bytes())
}

fn truthy(value: &JsonValue) -> bool {
    match value {
        JsonValue::Null => false,
        JsonValue::Bool(b) => *b,
        JsonValue::Number(n) => n.as_f64() != Some(0.0),
        JsonValue::String(s) => !s.is_empty(),
        JsonValue::Object(o) => !o.is_empty(),
        JsonValue::Array(a) => !a.is_empty(),
    }
}

pub fn session_fingerprints(
    rows: &[Vec<JsonValue>],
    fields: &[&str],
    branch_idx: Option<usize>,
) -> Result<Fingerprints, &'static str> {
    let index = |key: &str| fields.iter().position(|f| *f == key);
    let id = index("id").ok_or("missing id field")?;
    let msg = index("message_count");
    let end = index("end_reason");
    let parent = index("parent_session_id");
    let src = index("source");
    let placement_indices: Vec<_> = fields
        .iter()
        .enumerate()
        .filter_map(|(i, key)| SESSION_PLACEMENT_FIELDS.contains(key).then_some(i))
        .collect();
    let mut out = Fingerprints::new();
    for row in rows {
        if !truthy(row.get(id).ok_or("missing id value")?) {
            continue;
        }
        let raw = row.get(..fields.len()).ok_or("short projection row")?;
        let text = |pos: Option<usize>| -> String {
            match pos.map(|i| &row[i]).filter(|v| truthy(v)) {
                Some(JsonValue::String(s)) => s.clone(),
                Some(JsonValue::Bool(true)) => "True".into(),
                Some(v) => canonical_dumps(v),
                None => String::new(),
            }
        };
        let values = raw.iter().map(scalar_repr).collect::<Result<Vec<_>, _>>()?;
        let content = values.iter().map(String::as_str).collect::<Vec<_>>();
        let mut placement = placement_indices
            .iter()
            .map(|&i| content[i])
            .collect::<Vec<_>>();
        if let Some(i) = msg {
            let positive = match &raw[i] {
                JsonValue::Bool(b) => *b,
                v if !truthy(v) => false,
                v => v.as_f64().ok_or("invalid message_count")? > 0.0,
            };
            placement.push(if positive { "True" } else { "False" });
        }
        out.insert(
            text(Some(id)),
            SessionFingerprint {
                content: digest_values(&content),
                placement: digest_values(&placement),
                end_reason: text(end),
                parent_session_id: text(parent),
                source: text(src).trim().to_lowercase(),
                is_branch: branch_idx.and_then(|i| row.get(i)).is_some_and(truthy),
            },
        );
    }
    Ok(out)
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PruneCriteria {
        last_active_before => null,
        last_active_after => null,
        started_before => null,
        started_after => null,
        title_like => null,
        end_reason => null,
        cwd_prefix => null,
        min_messages => null,
        max_messages => null,
        model_like => null,
        provider => null,
        user_id => null,
        chat_id => null,
        chat_type => null,
        branch_like => null,
        min_tokens => null,
        max_tokens => null,
        min_cost => null,
        max_cost => null,
        min_tool_calls => null,
        max_tool_calls => null,
        archived => null,
        include_pinned => false,
        lineage_tips_only => false,
        include_open => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PruneCandidate {
        session_id [one SessionId],
        source,
        title,
        model,
        started_at,
        last_active,
        ended_at,
        message_count,
        archived,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PruneResult {
        count,
        deleted_ids [many SessionId] => [],
        incomplete => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PruneReclaimEstimate {
        prunable,
        total,
        prunable_bytes,
        total_bytes,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionExportRow {
        id [one SessionId],
        runtime_revision,
        runtime_generation,
        source,
        created_source,
        user_id,
        session_key,
        chat_id,
        chat_type,
        thread_id,
        display_name,
        origin_json,
        expiry_finalized,
        model,
        model_config,
        system_prompt,
        system_prompt_hash,
        parent_session_id [optional SessionId],
        started_at,
        ended_at,
        end_reason,
        message_count,
        tool_call_count,
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_write_tokens,
        reasoning_tokens,
        cwd,
        git_branch,
        git_repo_root,
        git_metadata_generation,
        billing_provider,
        billing_base_url,
        billing_mode,
        estimated_cost_usd,
        actual_cost_usd,
        cost_status,
        cost_source,
        pricing_version,
        title,
        title_source,
        last_activity_at,
        last_activity_description,
        last_activity_provenance,
        turn_started_at,
        api_call_count,
        handoff_state,
        handoff_platform,
        handoff_error,
        compression_failure_cooldown_until,
        compression_failure_error,
        compression_fallback_streak,
        compression_ineffective_count,
        compression_recovery_deadline,
        compression_overload_streak,
        profile_name,
        transport_profile,
        rewind_count,
        archived,
        auto_archived,
        pinned,
        hidden,
        last_read_at,
        tool_names,
        transcript_revision,
        prompt_cache_clock,
        project_id,
        last_active => null,
        reset_from [optional SessionId] => null,
        branched_from [optional SessionId] => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ForeignImportResult {
        session_id [one SessionId],
        already_imported,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ImportResult {
        ok,
        imported,
        skipped,
        detached,
        imported_ids [many SessionId] => [],
        skipped_ids [many SessionId] => [],
        errors => [],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    TreeServeFacts {
        served,
        chat_ids => [],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Fields {
        end_reason ["end_reason"],
        message_count ["message_count"],
        parent_session_id ["parent_session_id"],
        source ["source"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn change_detection_matches_python_reference() {
        let fields = ["id", "source", "message_count", "end_reason", "title"];
        let mut rows = vec![
            vec![
                json!("a"),
                json!(" CLI "),
                json!(1),
                json!(null),
                json!("日本語\n'"),
                json!(1),
            ],
            vec![json!("")],
        ];
        let first = session_fingerprints(&rows, &fields, Some(5)).unwrap();
        assert_eq!(first.len(), 1);
        let f = &first["a"];
        assert_eq!(f.source, "cli");
        assert!(f.is_branch);
        assert_eq!(
            f.content,
            [229, 158, 142, 180, 226, 11, 229, 147, 150, 62, 133, 214]
        );
        assert_eq!(
            f.placement,
            [59, 154, 46, 76, 248, 56, 157, 214, 101, 91, 153, 180]
        );
        rows[0][2] = json!(3);
        let second = session_fingerprints(&rows, &fields, None).unwrap();
        assert_eq!(second["a"].placement, f.placement);
        assert_ne!(second["a"].content, f.content);
        rows[0][2] = json!(0);
        assert_ne!(
            session_fingerprints(&rows, &fields, None).unwrap()["a"].placement,
            f.placement
        );
    }
    #[test]
    fn full_and_partial_final_blocks() {
        for (n, expected) in [
            (123, [91, 158, 196, 195, 85, 76, 1, 242, 46, 32, 16, 73]),
            (124, [155, 30, 141, 106, 239, 179, 87, 69, 232, 36, 44, 88]),
        ] {
            assert_eq!(digest_values(&[&format!("'{}'", "a".repeat(n))]), expected);
        }
    }
    #[test]
    fn foreign_import_requires_provenance_and_role() {
        assert!(ForeignOrigin::new("", "a", None).is_err());
        assert!(ForeignOrigin::new("agent", "", None).is_err());
        assert!(ForeignTurn::new("", "x").is_err());
        let origin = ForeignOrigin::new("agent", "path", None).unwrap();
        assert_eq!(
            JsonValue::Object(origin.as_dict()),
            json!({"tool":"agent","path":"path","foreign_session_id":null})
        );
    }
}
