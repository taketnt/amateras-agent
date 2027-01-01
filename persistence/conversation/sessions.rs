//! Conversation sessions contracts and local projections.
use super::super::core::identity::{JsonValue, SessionId};
use super::search::SenderScope;
use std::collections::HashMap;
use std::collections::HashSet;
pub type OnboardingEvent = JsonValue;
pub type OnboardingStep = JsonValue;
pub const RECOVERABLE_END_REASONS: &[&str] = &[
    "agent_close",
    "ws_orphan_reap",
    "superseded_by_resume",
    "startup_orphan_reap",
];
pub const END_REASON_COMPRESSION: &str = "compression";
pub const END_REASON_SESSION_RESET: &str = "session_reset";
pub const END_REASON_ADOPTED: &str = "adopted_by_profile";
pub const END_REASON_ORPHANED_COMPRESSION: &str = "orphaned_compression";
pub const BOUNDARY_END_REASONS: &[&str] = &[
    END_REASON_SESSION_RESET,
    "session_switch",
    "idle",
    "daily",
    "suspended",
    "resume_pending_expired",
    "new_session",
];
pub const INTERNAL_LISTING_SOURCES: &[&str] = &["kanban", "tool", "oneshot"];
pub const MAX_TITLE_LENGTH: i64 = 100;
pub const CANONICAL_BOT_CHAT_TITLE: &str = "Bot Chat";
pub const LOCAL_CHAT_PREFIX: &str = "local-";
pub const RETAG_GATE_PREFIX: &str = "kanban_worker_source_retagged:";
pub const PROVIDER_OUTAGE_PREFIX: &str = "provider_outage:";
pub const RETAG_SOURCE_FROM: &str = "cli";
pub const RETAG_SOURCE_TO: &str = "kanban";
pub const RUNTIME_LOCK_KEY: &str = "browser_model_lock";
pub const SESSION_ROW_COLUMNS: &[&str] = &[
    "id",
    "runtime_revision",
    "runtime_generation",
    "source",
    "created_source",
    "user_id",
    "session_key",
    "chat_id",
    "chat_type",
    "thread_id",
    "display_name",
    "origin_json",
    "expiry_finalized",
    "model",
    "model_config",
    "system_prompt",
    "system_prompt_hash",
    "parent_session_id",
    "started_at",
    "ended_at",
    "end_reason",
    "message_count",
    "tool_call_count",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "cwd",
    "git_branch",
    "git_repo_root",
    "git_metadata_generation",
    "title",
    "title_source",
    "last_activity_at",
    "last_activity_description",
    "last_activity_provenance",
    "turn_started_at",
    "api_call_count",
    "handoff_state",
    "handoff_platform",
    "handoff_error",
    "compression_failure_cooldown_until",
    "compression_failure_error",
    "compression_fallback_streak",
    "compression_ineffective_count",
    "compression_recovery_deadline",
    "compression_overload_streak",
    "profile_name",
    "transport_profile",
    "rewind_count",
    "archived",
    "auto_archived",
    "pinned",
    "hidden",
    "last_read_at",
    "tool_names",
    "transcript_revision",
    "prompt_cache_clock",
    "project_id",
];
pub const COMPACT_EXCLUDED_COLUMNS: &[&str] = &[
    "system_prompt",
    "system_prompt_hash",
    "git_metadata_generation",
];
pub const YOLO_KEY: &str = "yolo_mode";
pub const ONBOARDING_RUN_KEY: &str = "onboarding_run";
pub const ERROR_FINISH_REASONS: &[&str] = &["error", "agent_error", "content_filter"];
pub const SKILL_SCAFFOLD_PREFIX: &str = "[IMPORTANT: The user has invoked the ";
pub const AUTO_LOAD_SCAFFOLD_PREFIX: &str = "[IMPORTANT: The \"";
pub const PREVIEW_MAX_CHARS: i64 = 60;
pub const RECENT_BROWSE_CANDIDATE_CAP: i64 = 2048;
pub const RECENT_BROWSE_LINEAGE_CAP: i64 = 8192;
pub const ACTIVITY_DESCRIPTION_MAX: i64 = 120;
pub const ACTIVITY_PROVENANCE_UNKNOWN: &str = "unknown";
pub const ACTIVITY_PROVENANCES: &[&str] = &[
    ACTIVITY_PROVENANCE_UNKNOWN,
    "agent.compression",
    "agent.compression_timeout",
    "agent.compression_cooldown",
    "agent.compression_turnhold",
];
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SessionLineageKind {
    None,
    Delegate,
    Branch,
    Reset,
}
impl SessionLineageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Delegate => "delegate",
            Self::Branch => "branch",
            Self::Reset => "reset",
        }
    }
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum TitleSource {
    Derived,
    Llm,
    User,
}
impl TitleSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Derived => "derived",
            Self::Llm => "llm",
            Self::User => "user",
        }
    }
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SessionOrder {
    StartedAt,
    LastActive,
}
impl SessionOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StartedAt => "started_at",
            Self::LastActive => "last_active",
        }
    }
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SessionLifecycleStatus {
    Empty,
    Complete,
    Interrupted,
    Error,
}
impl SessionLifecycleStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Complete => "complete",
            Self::Interrupted => "interrupted",
            Self::Error => "error",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct NewSession {
    pub session_id: SessionId,
    pub source: String,
    pub model: Option<String>,
    pub cwd: Option<String>,
    pub parent_session_id: Option<SessionId>,
    pub lineage_kind: SessionLineageKind,
    pub session_key: Option<String>,
    pub chat_id: Option<String>,
    pub chat_type: Option<String>,
    pub thread_id: Option<String>,
    pub user_id: Option<String>,
    pub git_repo_root: Option<String>,
    pub model_config: Option<HashMap<String, JsonValue>>,
    pub system_prompt: Option<String>,
    pub display_name: Option<String>,
    pub origin: Option<HashMap<String, JsonValue>>,
    pub transport_profile: Option<String>,
    pub profile_name: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRecord {
    pub session_id: SessionId,
    pub source: String,
    pub created_source: Option<String>,
    pub user_id: Option<String>,
    pub session_key: Option<String>,
    pub chat_id: Option<String>,
    pub chat_type: Option<String>,
    pub thread_id: Option<String>,
    pub display_name: Option<String>,
    pub origin: Option<HashMap<String, JsonValue>>,
    pub expiry_finalized: bool,
    pub model: Option<String>,
    pub model_config: HashMap<String, JsonValue>,
    pub system_prompt: Option<String>,
    pub system_prompt_hash: Option<String>,
    pub parent_session_id: Option<SessionId>,
    pub lineage_kind: SessionLineageKind,
    pub reset_from: Option<SessionId>,
    pub branched_from: Option<SessionId>,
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
    pub api_call_count: i64,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub git_repo_root: Option<String>,
    pub git_metadata_generation: i64,
    pub title: Option<String>,
    pub title_source: Option<TitleSource>,
    pub last_activity_at: Option<f64>,
    pub last_activity_description: Option<String>,
    pub last_activity_provenance: Option<String>,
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
    pub archived: bool,
    pub auto_archived: bool,
    pub pinned: bool,
    pub hidden: bool,
    pub last_read_at: Option<f64>,
    pub tool_pin: Option<JsonValue>,
    pub transcript_revision: i64,
    pub runtime_revision: i64,
    pub runtime_generation: i64,
    pub lineage_origin_id: Option<SessionId>,
    pub model_config_corrupt: bool,
    pub model_config_json: Option<String>,
    pub origin_json: Option<String>,
    pub tool_names: Option<String>,
    pub prompt_cache_clock: Option<String>,
    pub project_id: Option<String>,
    pub fork_after_row_id: Option<i64>,
    pub turn_started_at: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionQuery {
    pub sources: Option<Vec<String>>,
    pub exclude_sources: Vec<String>,
    pub cwd_prefix: Option<String>,
    pub include_children: bool,
    pub min_message_count: i64,
    pub project_compression_tips: bool,
    pub order: SessionOrder,
    pub include_archived: bool,
    pub archived_only: bool,
    pub id_query: Option<String>,
    pub search_text: Option<String>,
    pub include_pinned: bool,
    pub session_key: Option<String>,
    pub include_hidden: bool,
    pub include_subagents: bool,
    pub local_created_sources: Option<Vec<String>>,
    pub workspace_key: Option<String>,
}
impl Default for SessionQuery {
    fn default() -> Self {
        Self {
            sources: Default::default(),
            exclude_sources: Default::default(),
            cwd_prefix: Default::default(),
            include_children: false,
            min_message_count: 0,
            project_compression_tips: true,
            order: SessionOrder::StartedAt,
            include_archived: false,
            archived_only: false,
            id_query: Default::default(),
            search_text: Default::default(),
            include_pinned: false,
            session_key: Default::default(),
            include_hidden: false,
            include_subagents: false,
            local_created_sources: Default::default(),
            workspace_key: Default::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionCountQuery {
    pub sources: Option<Vec<String>>,
    pub exclude_sources: Vec<String>,
    pub cwd_prefix: Option<String>,
    pub min_message_count: i64,
    pub include_archived: bool,
    pub archived_only: bool,
    pub exclude_children: bool,
    pub include_subagents: bool,
    pub local_created_sources: Option<Vec<String>>,
    pub include_hidden: bool,
}
impl Default for SessionCountQuery {
    fn default() -> Self {
        Self {
            sources: Default::default(),
            exclude_sources: Default::default(),
            cwd_prefix: Default::default(),
            min_message_count: 0,
            include_archived: false,
            archived_only: false,
            exclude_children: false,
            include_subagents: false,
            local_created_sources: Default::default(),
            include_hidden: true,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionWindow {
    pub limit: Option<i64>,
    pub offset: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionListEntry {
    pub session: SessionRecord,
    pub preview: String,
    pub unread: bool,
    pub last_active: Option<f64>,
    pub lineage_root_id: Option<SessionId>,
    pub lineage_ids: Vec<SessionId>,
    pub continuation_kind: Option<String>,
    pub compact: bool,
    pub first_branch_message: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionListRow {
    pub session_id: SessionId,
    pub source: String,
    pub title: Option<String>,
    pub started_at: f64,
    pub ended_at: Option<f64>,
    pub end_reason: Option<String>,
    pub parent_session_id: Option<SessionId>,
    pub message_count: i64,
    pub model: Option<String>,
    pub hidden: bool,
    pub archived: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRecencyEntry {
    pub session: SessionRecord,
    pub last_active: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CronRunEntry {
    pub entry: SessionListEntry,
    pub cron_job_id: String,
    pub cron_execution_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CronRunIdentity {
    pub cron_job_id: String,
    pub cron_execution_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DeclaredScopeIdentity {
    pub is_fork_child: bool,
    pub source: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionTitleRef {
    pub session_id: SessionId,
    pub title: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DeleteManyOutcome {
    pub deleted: i64,
    pub skipped_guarded: Vec<SessionId>,
    pub removed_ids: Vec<SessionId>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ArchiveChange {
    pub changed: bool,
    pub archived_ids: Vec<SessionId>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionEdge {
    pub session_id: SessionId,
    pub parent_session_id: Option<SessionId>,
    pub started_at: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct BotChatHead {
    pub owner: SessionId,
    pub tip: SessionId,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RosterSession {
    pub id: SessionId,
    pub resolved_id: SessionId,
    pub title: String,
    pub root_title: String,
    pub preview: String,
    pub started_at: f64,
    pub last_active: f64,
    pub message_count: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RosterWorker {
    pub id: SessionId,
    pub source: String,
    pub title: String,
    pub last_active: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RosterSessions {
    pub canonical_session: Option<RosterSession>,
    pub last_session: Option<RosterSession>,
    pub worker_session: Option<RosterWorker>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RecentSessionEntry {
    pub session_id: SessionId,
    pub source: String,
    pub model: Option<String>,
    pub title: Option<String>,
    pub started_at: f64,
    pub ended_at: Option<f64>,
    pub end_reason: Option<String>,
    pub message_count: i64,
    pub tool_call_count: i64,
    pub last_active: Option<f64>,
    pub preview: String,
    pub lineage_root_id: Option<SessionId>,
    pub unread: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RecentBrowseQuery {
    pub limit: i64,
    pub exclude_sources: Vec<String>,
    pub timeout_seconds: f64,
    pub candidate_limit: Option<i64>,
    pub lineage_limit: Option<i64>,
    pub sender_scope: Option<SenderScope>,
}
impl Default for RecentBrowseQuery {
    fn default() -> Self {
        Self {
            limit: 20,
            exclude_sources: Default::default(),
            timeout_seconds: 3.0,
            candidate_limit: Some(160),
            lineage_limit: Some(1280),
            sender_scope: Default::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionCwdUsage {
    pub cwd: String,
    pub sessions: i64,
    pub last_active: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SkillScaffoldedSession {
    pub session_id: SessionId,
    pub title: String,
    pub content: String,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RuntimeLock {
    pub model: Option<String>,
    pub provider: Option<String>,
    pub model_options: Option<HashMap<String, JsonValue>>,
    pub route_source: Option<String>,
    pub confirmed: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceSessionConfig {
    pub model_config: HashMap<String, JsonValue>,
    pub model: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct LiveListingRow {
    pub id: SessionId,
    pub source: String,
    pub title: Option<String>,
    pub started_at: f64,
    pub ended_at: Option<f64>,
    pub message_count: i64,
    pub model: Option<String>,
    pub hidden: bool,
    pub archived: bool,
    pub runtime_revision: i64,
    pub runtime_generation: i64,
    pub target_ended_at: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PendingAdmissionRef {
    pub admission_id: String,
    pub seq: i64,
    pub status: String,
    pub started_at: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct LiveListingFacts {
    pub rows: HashMap<SessionId, LiveListingRow>,
    pub pending: HashMap<SessionId, Vec<PendingAdmissionRef>>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PickerRoot {
    pub cwd: Option<String>,
    pub git_repo_root: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PickerSegment {
    pub preview: String,
    pub git_branch: Option<String>,
    pub pinned: bool,
    pub last_active: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PickerFacts {
    pub roots: HashMap<SessionId, PickerRoot>,
    pub segments: HashMap<SessionId, PickerSegment>,
    pub last_replies: HashMap<SessionId, Option<String>>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct OnboardingAdvance {
    pub session_id: Option<SessionId>,
    pub was_active: bool,
    pub step: Option<OnboardingStep>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CreateExclusiveOptions {
    pub source: String,
    pub model: Option<String>,
    pub model_config: Option<HashMap<String, JsonValue>>,
    pub system_prompt: Option<String>,
    pub title: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DeleteOptions {
    pub expected_ids: Option<Vec<SessionId>>,
    pub expected_display: Option<HashMap<SessionId, Vec<HashMap<String, JsonValue>>>>,
    pub refuse_guarded: bool,
    pub include_compression_chain: bool,
    pub media_root: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DeleteManyOptions {
    pub skip_guarded: bool,
    pub include_compression_chain: bool,
    pub media_root: String,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TouchActivityOptions {
    pub description: Option<String>,
    pub provenance: Option<String>,
    pub turn_started_at: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SearchSessionsOptions {
    pub sources: Option<Vec<String>>,
    pub workspace_key: Option<String>,
    pub local_created_sources: Option<Vec<String>>,
    pub skip_launch_stubs: bool,
    pub window: SessionWindow,
}
impl Default for SearchSessionsOptions {
    fn default() -> Self {
        Self {
            sources: Default::default(),
            workspace_key: Default::default(),
            local_created_sources: Default::default(),
            skip_launch_stubs: false,
            window: SessionWindow {
                limit: Some(20),
                offset: 0,
            },
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SearchByIdOptions {
    pub limit: i64,
    pub include_archived: bool,
    pub sources: Option<Vec<String>>,
    pub exclude_sources: Vec<String>,
}
impl Default for SearchByIdOptions {
    fn default() -> Self {
        Self {
            limit: 20,
            include_archived: true,
            sources: Default::default(),
            exclude_sources: Default::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CountBySourceOptions {
    pub include_archived: bool,
    pub archived_only: bool,
    pub exclude_children: bool,
}
pub trait SessionRepository {
    type Error;

    fn create(&self, spec: NewSession) -> Result<SessionId, Self::Error>;
    fn create_exclusive(
        &self,
        session_id: SessionId,
        options: CreateExclusiveOptions,
    ) -> Result<SessionRecord, Self::Error>;
    fn end(&self, session_id: SessionId, reason: String) -> Result<(), Self::Error>;
    fn reopen(&self, session_id: SessionId) -> Result<(), Self::Error>;
    fn retire_undrained_queue_rows(&self, session_id: SessionId) -> Result<i64, Self::Error>;
    fn promote_to_reset(&self, session_id: SessionId, reason: String) -> Result<bool, Self::Error>;
    fn reopen_if_explicitly_closed(
        &self,
        session_id: SessionId,
        provenance: String,
        patience_s: Option<f64>,
    ) -> Result<Option<String>, Self::Error>;
    fn discard_unadmitted(
        &self,
        session_id: SessionId,
        media_root: String,
    ) -> Result<Vec<SessionId>, Self::Error>;
    fn set_title(&self, session_id: SessionId, title: Option<String>) -> Result<bool, Self::Error>;
    fn set_auto_title(
        &self,
        session_id: SessionId,
        title: String,
        source: TitleSource,
    ) -> Result<bool, Self::Error>;
    fn set_title_source(
        &self,
        session_id: SessionId,
        source: TitleSource,
    ) -> Result<bool, Self::Error>;
    fn retitle_canonical_bot_chat(
        &self,
        session_id: SessionId,
        title: String,
    ) -> Result<bool, Self::Error>;
    fn replace_session_config(
        &self,
        session_id: SessionId,
        command: ReplaceSessionConfig,
    ) -> Result<(), Self::Error>;
    fn patch_model_config(
        &self,
        session_id: SessionId,
        patch: HashMap<String, Option<JsonValue>>,
    ) -> Result<(), Self::Error>;
    fn patch_model_config_at_tip(
        &self,
        session_id: SessionId,
        patch: HashMap<String, Option<JsonValue>>,
    ) -> Result<SessionId, Self::Error>;
    fn advance_onboarding_run(
        &self,
        session_id: SessionId,
        event: OnboardingEvent,
        now: f64,
    ) -> Result<OnboardingAdvance, Self::Error>;
    fn update_model(
        &self,
        session_id: SessionId,
        model: String,
        provider: Option<String>,
        base_url: Option<String>,
        api_mode: Option<String>,
    ) -> Result<(), Self::Error>;
    fn set_runtime_lock(&self, session_id: SessionId, lock: RuntimeLock)
        -> Result<(), Self::Error>;
    fn set_yolo(&self, session_id: SessionId, enabled: bool) -> Result<(), Self::Error>;
    fn update_system_prompt(
        &self,
        session_id: SessionId,
        system_prompt: Option<String>,
    ) -> Result<(), Self::Error>;
    fn request_prompt_refresh(&self, session_id: Option<SessionId>) -> Result<i64, Self::Error>;
    fn update_tool_pin(
        &self,
        session_id: SessionId,
        tool_pin: Option<JsonValue>,
    ) -> Result<(), Self::Error>;
    fn update_cwd(
        &self,
        session_id: SessionId,
        cwd: String,
        git_branch: Option<String>,
        git_repo_root: Option<String>,
        replace_git_meta: bool,
    ) -> Result<Option<i64>, Self::Error>;
    fn publish_git_metadata(
        &self,
        session_id: SessionId,
        cwd: String,
        generation: i64,
        git_branch: Option<String>,
        git_repo_root: Option<String>,
    ) -> Result<bool, Self::Error>;
    fn set_archived(
        &self,
        session_id: SessionId,
        archived: bool,
        notify: bool,
    ) -> Result<ArchiveChange, Self::Error>;
    fn set_pinned(&self, session_id: SessionId, pinned: bool) -> Result<bool, Self::Error>;
    fn set_hidden(&self, session_id: SessionId, hidden: bool) -> Result<bool, Self::Error>;
    fn set_read(&self, session_id: SessionId, read: bool) -> Result<bool, Self::Error>;
    fn unarchive_recoverable(&self, session_id: SessionId) -> Result<bool, Self::Error>;
    fn delete(
        &self,
        session_id: SessionId,
        options: DeleteOptions,
    ) -> Result<Vec<SessionId>, Self::Error>;
    fn delete_many(
        &self,
        session_ids: Vec<SessionId>,
        options: DeleteManyOptions,
    ) -> Result<DeleteManyOutcome, Self::Error>;
    fn delete_if_empty(
        &self,
        session_id: SessionId,
        media_root: String,
    ) -> Result<Vec<SessionId>, Self::Error>;
    fn delete_empty(&self, media_root: String) -> Result<Vec<SessionId>, Self::Error>;
    fn backfill_repo_roots(&self, cwd_to_root: HashMap<String, String>) -> Result<(), Self::Error>;
    fn backfill_session_owners(&self, stamp: Option<String>) -> Result<i64, Self::Error>;
    fn retag_worker_sessions(&self, workspaces_root: String) -> Result<i64, Self::Error>;
    fn touch_activity(
        &self,
        session_id: SessionId,
        at: Option<f64>,
        options: TouchActivityOptions,
    ) -> Result<(), Self::Error>;
    fn clear_activity_labels(&self, session_id: SessionId) -> Result<(), Self::Error>;
    fn get(&self, session_id: SessionId) -> Result<Option<SessionRecord>, Self::Error>;
    fn owns_session(&self, session_id: SessionId) -> Result<bool, Self::Error>;
    fn store_owner(&self) -> Result<Option<String>, Self::Error>;
    fn resolve_id(&self, id_or_prefix: String) -> Result<Option<SessionId>, Self::Error>;
    fn is_kanban_owned(&self, session_id: SessionId) -> Result<bool, Self::Error>;
    fn declared_scope_identity(
        &self,
        session_id: SessionId,
    ) -> Result<DeclaredScopeIdentity, Self::Error>;
    fn get_title(&self, session_id: SessionId) -> Result<Option<String>, Self::Error>;
    fn get_title_source(&self, session_id: SessionId) -> Result<Option<TitleSource>, Self::Error>;
    fn get_by_title(&self, title: String) -> Result<Option<SessionRecord>, Self::Error>;
    fn resolve_by_title(&self, title: String) -> Result<Option<SessionId>, Self::Error>;
    fn next_title_in_lineage(&self, base_title: String) -> Result<String, Self::Error>;
    fn title_holder(
        &self,
        title: String,
        excluding: SessionId,
    ) -> Result<Option<SessionId>, Self::Error>;
    fn title_by_id_or_key(
        &self,
        session_id: Option<SessionId>,
        session_key: Option<String>,
    ) -> Result<Option<SessionTitleRef>, Self::Error>;
    fn get_model_config_value(
        &self,
        session_id: SessionId,
        key: String,
        default: JsonValue,
    ) -> Result<JsonValue, Self::Error>;
    fn session_ids_with_model_config_key(&self, key: String)
        -> Result<Vec<SessionId>, Self::Error>;
    fn recent_model_config_key_ids(
        &self,
        key: String,
        limit: i64,
    ) -> Result<Vec<SessionId>, Self::Error>;
    fn prompt_refresh_epoch(&self, session_id: SessionId) -> Result<i64, Self::Error>;
    fn count_with_stored_prompt(&self) -> Result<i64, Self::Error>;
    fn delete_targets(&self, session_id: SessionId) -> Result<Vec<SessionId>, Self::Error>;
    fn is_empty_candidate(&self, session_id: SessionId) -> Result<bool, Self::Error>;
    fn count_empty(&self) -> Result<i64, Self::Error>;
    fn list_sessions(
        &self,
        query: SessionQuery,
        window: SessionWindow,
        compact_rows: bool,
        include_preview: bool,
    ) -> Result<Vec<SessionListEntry>, Self::Error>;
    fn previews_for(
        &self,
        session_ids: Vec<SessionId>,
    ) -> Result<HashMap<SessionId, String>, Self::Error>;
    fn search_sessions(
        &self,
        options: SearchSessionsOptions,
    ) -> Result<Vec<SessionRecencyEntry>, Self::Error>;
    fn list_row(&self, session_id: SessionId) -> Result<Option<SessionListRow>, Self::Error>;
    fn summary(
        &self,
        session_id: SessionId,
        compact_rows: bool,
    ) -> Result<Option<SessionListEntry>, Self::Error>;
    fn summaries_by_ids(
        &self,
        session_ids: Vec<SessionId>,
        compact_rows: bool,
        include_preview: bool,
    ) -> Result<HashMap<SessionId, SessionListEntry>, Self::Error>;
    fn records_created_surface(&self) -> Result<bool, Self::Error>;
    fn last_active(&self, session_id: SessionId) -> Result<Option<f64>, Self::Error>;
    fn search_by_id(
        &self,
        text: String,
        options: SearchByIdOptions,
    ) -> Result<Vec<SessionListEntry>, Self::Error>;
    fn count_sessions(&self, query: SessionCountQuery) -> Result<i64, Self::Error>;
    fn count_at_least(&self, minimum: i64) -> Result<bool, Self::Error>;
    fn count_by_source(
        &self,
        options: CountBySourceOptions,
    ) -> Result<HashMap<String, i64>, Self::Error>;
    fn lifecycle_statuses(
        &self,
        session_ids: Vec<SessionId>,
    ) -> Result<HashMap<SessionId, SessionLifecycleStatus>, Self::Error>;
    fn descendants(&self, session_id: SessionId) -> Result<Vec<SessionEdge>, Self::Error>;
    fn roster_sessions(
        &self,
        owner_user_id: Option<String>,
        owner: Option<crate::persistence::authority::vocabulary::OwnerRule>,
    ) -> Result<RosterSessions, Self::Error>;
    fn list_gateway_sessions(
        &self,
        platform: Option<String>,
        active_only: bool,
    ) -> Result<Vec<SessionRecencyEntry>, Self::Error>;
    fn list_recent_sessions(
        &self,
        query: RecentBrowseQuery,
    ) -> Result<Vec<RecentSessionEntry>, Self::Error>;
    fn list_cron_job_runs(
        &self,
        job_id: String,
        window: SessionWindow,
    ) -> Result<Vec<CronRunEntry>, Self::Error>;
    fn cron_run_identity(
        &self,
        session_id: SessionId,
    ) -> Result<Option<CronRunIdentity>, Self::Error>;
    fn list_skill_scaffolded_sessions(
        &self,
        limit: i64,
    ) -> Result<Vec<SkillScaffoldedSession>, Self::Error>;
    fn distinct_session_cwds(
        &self,
        include_archived: bool,
    ) -> Result<Vec<SessionCwdUsage>, Self::Error>;
    fn live_listing_facts(
        &self,
        session_ids: Vec<SessionId>,
    ) -> Result<LiveListingFacts, Self::Error>;
    fn first_session_started_at(&self) -> Result<Option<f64>, Self::Error>;
    fn longest_session_id(&self) -> Result<Option<SessionId>, Self::Error>;
    fn sessions_in_workspace(
        &self,
        session_ids: Vec<SessionId>,
        workspace: String,
    ) -> Result<HashSet<SessionId>, Self::Error>;
    fn picker_session_facts(
        &self,
        root_ids: Vec<SessionId>,
        segment_ids: Vec<SessionId>,
        reply_ids: Vec<SessionId>,
    ) -> Result<PickerFacts, Self::Error>;
    fn subagent_session_ids(
        &self,
        subagent_id: String,
        marker_key: String,
    ) -> Result<Vec<SessionId>, Self::Error>;
}
pub const AUTOMATIC_END_REASONS: &[&str] = &[
    "agent_close",
    "ws_orphan_reap",
    "superseded_by_resume",
    "startup_orphan_reap",
    "tui_shutdown",
    "ws_disconnect",
    "idle_timeout",
    "lru_evict",
];
pub fn is_automatic_end_reason(reason: Option<&str>) -> bool {
    reason.is_some_and(|r| AUTOMATIC_END_REASONS.contains(&r))
}
pub fn is_explicit_close_reason(reason: Option<&str>) -> bool {
    !is_automatic_end_reason(reason)
        && reason != Some(END_REASON_COMPRESSION)
        && !reason.is_some_and(|r| BOUNDARY_END_REASONS.contains(&r))
}
pub fn bound_activity_description(description: Option<&str>) -> String {
    let s = description.unwrap_or_default().trim();
    if s.chars().count() <= ACTIVITY_DESCRIPTION_MAX as usize {
        return s.to_owned();
    }
    s.chars()
        .take(ACTIVITY_DESCRIPTION_MAX as usize - 1)
        .chain(['…'])
        .collect()
}
pub fn normalize_activity_provenance(value: Option<&str>) -> &str {
    value
        .map(str::trim)
        .filter(|v| ACTIVITY_PROVENANCES.contains(v))
        .unwrap_or(ACTIVITY_PROVENANCE_UNKNOWN)
}
pub fn workspace_key(row: &JsonValue) -> Option<&str> {
    ["git_repo_root", "cwd"]
        .into_iter()
        .filter_map(|k| row[k].as_str().map(str::trim))
        .find(|s| !s.is_empty())
}
pub fn parse_model_config(raw: &JsonValue) -> serde_json::Map<String, JsonValue> {
    match raw {
        JsonValue::Object(m) => m.clone(),
        JsonValue::String(s) => serde_json::from_str(s).unwrap_or_default(),
        _ => Default::default(),
    }
}
pub fn is_corrupt_model_config(raw: &JsonValue) -> bool {
    raw.as_str()
        .is_some_and(|s| !s.trim().is_empty() && serde_json::from_str::<JsonValue>(s).is_err())
}
pub fn session_yolo_enabled(raw: &JsonValue) -> bool {
    parse_model_config(raw)
        .get(YOLO_KEY)
        .is_some_and(super::messages::truthy)
}
pub fn sanitize_title(title: Option<&str>) -> Result<Option<String>, String> {
    let cleaned=title.unwrap_or_default().chars().filter(|c|!matches!(*c as u32,0..=8|11|12|14..=31|127|0x200b..=0x200f|0x2028..=0x202e|0x2060..=0x2069|0xfeff|0xfffc|0xfff9..=0xfffb)).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let len = cleaned.chars().count();
    if len > MAX_TITLE_LENGTH as usize {
        return Err(format!(
            "Title too long ({len} chars, max {MAX_TITLE_LENGTH})"
        ));
    }
    Ok((len > 0).then_some(cleaned))
}
impl NewSession {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.session_id.0.is_empty() || self.source.is_empty() {
            return Err("session id and source must be non-empty");
        }
        if self.lineage_kind != SessionLineageKind::None
            && self
                .parent_session_id
                .as_ref()
                .is_none_or(|id| id.0.is_empty())
        {
            return Err("lineage requires parent_session_id");
        }
        Ok(())
    }
}
impl SessionWindow {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.limit.is_some_and(|n| n < 0) || self.offset < 0 {
            return Err("negative session window");
        }
        Ok(())
    }
}
impl RecentBrowseQuery {
    pub fn normalized(mut self) -> Self {
        self.limit = self.limit.max(1);
        self.timeout_seconds = self.timeout_seconds.max(0.0);
        let candidate = self
            .candidate_limit
            .unwrap_or_else(|| self.limit.saturating_mul(8).max(128))
            .min(RECENT_BROWSE_CANDIDATE_CAP)
            .max(self.limit);
        self.candidate_limit = Some(candidate);
        self.lineage_limit = Some(
            self.lineage_limit
                .unwrap_or_else(|| candidate.saturating_mul(8))
                .min(RECENT_BROWSE_LINEAGE_CAP)
                .max(candidate),
        );
        self
    }
}
impl ReplaceSessionConfig {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.model.as_deref() == Some("") {
            return Err("model must be absent or non-empty");
        }
        Ok(())
    }
}
impl BotChatHead {
    pub fn resolve(
        session_id: SessionId,
        lineage_owner: impl FnOnce(&SessionId) -> SessionId,
        current_segments: impl FnOnce(&[SessionId]) -> HashMap<SessionId, SessionId>,
    ) -> Self {
        let owner = lineage_owner(&session_id);
        let tip = current_segments(std::slice::from_ref(&owner))
            .remove(&owner)
            .unwrap_or(session_id);
        Self { owner, tip }
    }
    pub fn matches(&self, other: &Self) -> bool {
        self.owner == other.owner || self.tip == other.tip
    }
    pub fn display_title<'a>(
        root: Option<&'a str>,
        end_reason: Option<&str>,
        tip: Option<&'a str>,
    ) -> &'a str {
        (if end_reason == Some(END_REASON_COMPRESSION) {
            tip
        } else {
            root
        })
        .unwrap_or_default()
    }
}
impl RuntimeLock {
    pub fn as_mapping(&self) -> JsonValue {
        serde_json::json!({"model":self.model.as_deref().unwrap_or_default(),"provider":self.provider.as_deref().unwrap_or_default(),"route_source":self.route_source.as_deref().unwrap_or_default(),"model_options":self.model_options.clone().unwrap_or_default(),"confirmed":self.confirmed})
    }
}
use serde_json::json;
impl SessionRecord {
    pub fn as_session_row(&self) -> JsonValue {
        let mut row = json!({});
        row["id"] = json!(self.session_id.0);
        row["runtime_revision"] = json!(self.runtime_revision);
        row["runtime_generation"] = json!(self.runtime_generation);
        row["source"] = json!(self.source);
        row["created_source"] = json!(self.created_source);
        row["user_id"] = json!(self.user_id);
        row["session_key"] = json!(self.session_key);
        row["chat_id"] = json!(self.chat_id);
        row["chat_type"] = json!(self.chat_type);
        row["thread_id"] = json!(self.thread_id);
        row["display_name"] = json!(self.display_name);
        row["origin_json"] = json!(self.origin_json);
        row["expiry_finalized"] = json!(i64::from(self.expiry_finalized));
        row["model"] = json!(self.model);
        row["model_config"] = json!(self.model_config_json);
        row["system_prompt"] = json!(self.system_prompt);
        row["system_prompt_hash"] = json!(self.system_prompt_hash);
        row["parent_session_id"] = json!(self.parent_session_id.as_ref().map(|id| &id.0));
        row["started_at"] = json!(self.started_at);
        row["ended_at"] = json!(self.ended_at);
        row["end_reason"] = json!(self.end_reason);
        row["message_count"] = json!(self.message_count);
        row["tool_call_count"] = json!(self.tool_call_count);
        row["input_tokens"] = json!(self.input_tokens);
        row["output_tokens"] = json!(self.output_tokens);
        row["cache_read_tokens"] = json!(self.cache_read_tokens);
        row["cache_write_tokens"] = json!(self.cache_write_tokens);
        row["reasoning_tokens"] = json!(self.reasoning_tokens);
        row["cwd"] = json!(self.cwd);
        row["git_branch"] = json!(self.git_branch);
        row["git_repo_root"] = json!(self.git_repo_root);
        row["git_metadata_generation"] = json!(self.git_metadata_generation);
        row["title"] = json!(self.title);
        row["title_source"] = json!(self.title_source.map(TitleSource::as_str));
        row["last_activity_at"] = json!(self.last_activity_at);
        row["last_activity_description"] = json!(self.last_activity_description);
        row["last_activity_provenance"] = json!(self.last_activity_provenance);
        row["turn_started_at"] = json!(self.turn_started_at);
        row["api_call_count"] = json!(self.api_call_count);
        row["handoff_state"] = json!(self.handoff_state);
        row["handoff_platform"] = json!(self.handoff_platform);
        row["handoff_error"] = json!(self.handoff_error);
        row["compression_failure_cooldown_until"] = json!(self.compression_failure_cooldown_until);
        row["compression_failure_error"] = json!(self.compression_failure_error);
        row["compression_fallback_streak"] = json!(self.compression_fallback_streak);
        row["compression_ineffective_count"] = json!(self.compression_ineffective_count);
        row["compression_recovery_deadline"] = json!(self.compression_recovery_deadline);
        row["compression_overload_streak"] = json!(self.compression_overload_streak);
        row["profile_name"] = json!(self.profile_name);
        row["transport_profile"] = json!(self.transport_profile);
        row["rewind_count"] = json!(self.rewind_count);
        row["archived"] = json!(i64::from(self.archived));
        row["auto_archived"] = json!(i64::from(self.auto_archived));
        row["pinned"] = json!(i64::from(self.pinned));
        row["hidden"] = json!(i64::from(self.hidden));
        row["last_read_at"] = json!(self.last_read_at);
        row["tool_names"] = json!(self.tool_names);
        row["transcript_revision"] = json!(self.transcript_revision);
        row["prompt_cache_clock"] = json!(self.prompt_cache_clock);
        row["project_id"] = json!(self.project_id);
        for (key, id) in [
            ("_reset_from", &self.reset_from),
            ("_branched_from", &self.branched_from),
        ] {
            if let Some(id) = id.as_ref().filter(|id| !id.0.is_empty()) {
                row[key] = json!(id.0)
            }
        }
        if let Some(id) = self.fork_after_row_id {
            row["fork_after_row_id"] = json!(id)
        }
        if self.model_config.get("_voice_chat") == Some(&JsonValue::Bool(true)) {
            row["_voice_chat"] = json!(true)
        }
        row
    }
}
impl SessionListEntry {
    fn head_cells(&self) -> JsonValue {
        let mut row = self.session.as_session_row();
        if self.compact {
            if let Some(m) = row.as_object_mut() {
                for k in COMPACT_EXCLUDED_COLUMNS {
                    m.remove(*k);
                }
            }
        }
        row["last_active"] = json!(self.last_active);
        row["preview"] = json!(self.preview);
        if let Some(s) = self.first_branch_message.as_ref().filter(|s| !s.is_empty()) {
            row["first_branch_message"] = json!(s)
        }
        row
    }
    pub fn as_list_row(&self) -> JsonValue {
        let mut row = self.head_cells();
        if let Some(id) = &self.lineage_root_id {
            row["_lineage_root_id"] = json!(id.0);
            row["continuation_kind"] = json!(self.continuation_kind)
        }
        if self.lineage_root_id.is_some() || !self.lineage_ids.is_empty() {
            row["_lineage_ids"] = json!(self.lineage_ids.iter().map(|id| &id.0).collect::<Vec<_>>())
        }
        row["unread"] = json!(self.unread);
        row
    }
}
impl CronRunEntry {
    pub fn as_cron_row(&self) -> JsonValue {
        let mut row = self.entry.head_cells();
        row["cron_execution_id"] = json!(self.cron_execution_id);
        row["cron_job_id"] = json!(self.cron_job_id);
        row
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleConflict {
    pub title: String,
    pub holder: SessionId,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalTitleLocked {
    pub session_id: SessionId,
}
#[derive(Debug, Clone, PartialEq)]
pub struct SessionExists {
    pub existing: SessionRecord,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentBrowseTimeout {
    pub cause: String,
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionCountQuery {
        sources => null,
        exclude_sources => [],
        cwd_prefix => null,
        min_message_count => 0,
        include_archived => false,
        archived_only => false,
        exclude_children => false,
        include_subagents => false,
        local_created_sources => null,
        include_hidden => true,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionListRow {
        session_id [one SessionId],
        source,
        title,
        started_at,
        ended_at,
        end_reason,
        parent_session_id [optional SessionId],
        message_count,
        model,
        hidden,
        archived,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    CronRunIdentity {
        cron_job_id,
        cron_execution_id,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    DeclaredScopeIdentity {
        is_fork_child,
        source,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionTitleRef {
        session_id [one SessionId],
        title,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    DeleteManyOutcome {
        deleted,
        skipped_guarded [many SessionId],
        removed_ids [many SessionId],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ArchiveChange {
        changed,
        archived_ids [many SessionId] => [],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionEdge {
        session_id [one SessionId],
        parent_session_id [optional SessionId],
        started_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    BotChatHead {
        owner [one SessionId],
        tip [one SessionId],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RosterSession {
        id [one SessionId],
        resolved_id [one SessionId],
        title,
        root_title,
        preview,
        started_at,
        last_active,
        message_count,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RosterWorker {
        id [one SessionId],
        source,
        title,
        last_active,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RecentSessionEntry {
        session_id [one SessionId],
        source,
        model,
        title,
        started_at,
        ended_at,
        end_reason,
        message_count,
        tool_call_count,
        last_active,
        preview,
        lineage_root_id [optional SessionId],
        unread,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionCwdUsage {
        cwd,
        sessions,
        last_active,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SkillScaffoldedSession {
        session_id [one SessionId],
        title,
        content,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RuntimeLock {
        model => null,
        provider => null,
        model_options => null,
        route_source => null,
        confirmed => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    LiveListingRow {
        id [one SessionId],
        source,
        title,
        started_at,
        ended_at,
        message_count,
        model,
        hidden,
        archived,
        runtime_revision,
        runtime_generation,
        target_ended_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PendingAdmissionRef {
        admission_id,
        seq,
        status,
        started_at => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PickerRoot {
        cwd,
        git_repo_root,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PickerSegment {
        preview,
        git_branch,
        pinned,
        last_active,
    }
}

crate::native::records::labels! {
    SessionLineageKind {
        None => "none",
        Delegate => "delegate",
        Branch => "branch",
        Reset => "reset",
    }
}

crate::native::records::labels! {
    TitleSource {
        Derived => "derived",
        Llm => "llm",
        User => "user",
    }
}

crate::native::records::labels! {
    SessionOrder {
        StartedAt => "started_at",
        LastActive => "last_active",
    }
}

crate::native::records::labels! {
    SessionLifecycleStatus {
        Empty => "empty",
        Complete => "complete",
        Interrupted => "interrupted",
        Error => "error",
    }
}

crate::native::patterns::compiled!(TITLE_CONTROL_PATTERN, r#"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]"#);

crate::native::patterns::compiled!(
    TITLE_INVISIBLE_PATTERN,
    r#"[\x{200b}-\x{200f}\x{2028}-\x{202e}\x{2060}-\x{2069}\x{feff}\x{fffc}\x{fff9}-\x{fffb}]"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        cwd || "",
        git_repo_root || "",
    }
}

crate::native::inputs::assign! {
    Markers {
        set_fork_after_row_id ["fork_after_row_id"],
    }
    Row {
        set_continuation_kind ["continuation_kind"],
        set_first_branch_message ["first_branch_message"],
        set_lineage_ids ["_lineage_ids"],
        set_lineage_root_id ["_lineage_root_id"],
        set_unread ["unread"],
    }
}

crate::native::inputs::normalized! {
    Row {
        cwd_strip ["cwd"] trim false true => "",
        git_repo_root_strip ["git_repo_root"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn titles_and_activity_are_character_bounded() {
        assert_eq!(
            sanitize_title(Some("　空\u{200b}白\t\n 例\u{7f}"))
                .unwrap()
                .as_deref(),
            Some("空白 例")
        );
        assert!(sanitize_title(Some(&"例".repeat(101))).is_err());
        let a = bound_activity_description(Some(&"和".repeat(121)));
        assert_eq!(a.chars().count(), 120);
        assert!(a.ends_with('…'));
    }
    #[test]
    fn distinguish_end_and_config_states() {
        assert!(is_explicit_close_reason(None));
        assert!(!is_explicit_close_reason(Some("compression")));
        assert!(!is_explicit_close_reason(Some("idle")));
        assert!(is_corrupt_model_config(&json!("{")));
        assert!(!is_corrupt_model_config(&json!("[]")));
        assert!(session_yolo_enabled(&json!("{\"yolo_mode\":true}")));
        assert_eq!(
            workspace_key(&json!({"git_repo_root":" ","cwd":" x "})),
            Some("x")
        );
    }
    #[test]
    fn bounded_browse() {
        let q = RecentBrowseQuery {
            limit: 0,
            timeout_seconds: -1.,
            candidate_limit: Some(i64::MAX),
            lineage_limit: None,
            ..Default::default()
        }
        .normalized();
        assert_eq!(
            (
                q.limit,
                q.timeout_seconds,
                q.candidate_limit,
                q.lineage_limit
            ),
            (1, 0., Some(2048), Some(8192))
        );
    }
}
