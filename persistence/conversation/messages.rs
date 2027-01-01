//! Conversation messages contracts and local projections.
use super::super::core::conventions::RowVisibility;
use super::super::core::identity::{JsonValue, MessageId, SessionId};
use std::collections::HashMap;
use std::collections::HashSet;
pub type ToolCallUids = HashMap<String, JsonValue>;
use serde_json::json;
pub const WHOLE_CARD_TOOL_NAMES: &[&str] = &[
    "edit_file",
    "patch",
    "write_file",
    "clarify",
    "todo",
    "todo_list",
    "image_generate",
    "delegate_task",
    "manage_connections",
    "setup_mcp",
    "manage_catalog",
    "set_theme",
    "setup_beat",
    "tool_call",
    "message_agent",
    "text_to_speech",
    "browser_take_screenshot",
    "vision_analyze",
    "web_search",
];
pub const GENERIC_LARGE_TEXT_TOOL_NAMES: &[&str] = &[
    "terminal",
    "execute_code",
    "read_file",
    "search_files",
    "list_files",
    "web_extract",
    "browser_exec",
    "browser_snapshot",
    "skill_view",
    "session_search",
];
pub const CONTENT_JSON_PREFIX: &str = "\0json:";
pub const DB_PERSISTED_MARKER_KEY: &str = "_db_persisted";
pub const QUEUED_PROMPT_METADATA_KEY: &str = "_queued_prompt";
pub const CONTENT_REFUSED_DISPLAY_KIND: &str = "content_refused";
pub const CONTENT_REFUSED_METADATA_KEY: &str = "content_refused";
pub const CONTENT_REFUSED_NOTICE: &str =
    "This message was refused by the model's safety filter — try a different query.";
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum TranscriptView {
    Active,
    Display,
    All,
}
impl TranscriptView {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Display => "display",
            Self::All => "all",
        }
    }
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ReplaceMode {
    Destructive,
    PreserveExistingArchive,
    ArchiveDropped,
}
impl ReplaceMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Destructive => "destructive",
            Self::PreserveExistingArchive => "preserve_existing_archive",
            Self::ArchiveDropped => "archive_dropped",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct NewMessage {
    pub role: String,
    pub content: JsonValue,
    pub timestamp: Option<f64>,
    pub tool_calls: Vec<JsonValue>,
    pub tool_name: Option<String>,
    pub tool_call_id: Option<String>,
    pub display_kind: Option<String>,
    pub compressed_summary: bool,
    pub api_content: Option<String>,
    pub display_metadata: Option<HashMap<String, JsonValue>>,
    pub platform_message_id: Option<String>,
    pub observed: bool,
    pub effect_disposition: Option<String>,
    pub finish_reason: Option<String>,
    pub reasoning: Option<String>,
    pub reasoning_content: Option<String>,
    pub reasoning_details: Option<JsonValue>,
    pub codex_reasoning_items: Option<JsonValue>,
    pub codex_message_items: Option<JsonValue>,
    pub repair_target: Option<MessageId>,
    pub db_row_snapshot: Option<String>,
    pub message_uid: Option<String>,
    pub absorbed_message_uids: Vec<String>,
    pub tool_call_uids: Option<ToolCallUids>,
    pub tool_call_uid: Option<String>,
    pub token_count: Option<i64>,
    pub data_use: Vec<String>,
    pub merged_durable_rows: i64,
    pub unnamed_durable_rows: i64,
    pub absorbed_row_ids: Vec<MessageId>,
    pub restored_from_store: bool,
    pub tool_write_retry: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RowStamp {
    pub id: MessageId,
    pub timestamp: f64,
    pub db_row_snapshot: Option<String>,
    pub message_uid: String,
    pub tool_call_uids: Option<ToolCallUids>,
    pub tool_call_uid: Option<String>,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum RowDisposition {
    Appended,
    Repaired,
    Adopted,
}
impl RowDisposition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Appended => "appended",
            Self::Repaired => "repaired",
            Self::Adopted => "adopted",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct RowOutcome {
    pub id: MessageId,
    pub disposition: RowDisposition,
    pub timestamp: f64,
    pub db_row_snapshot: String,
    pub canonical_row: Option<HashMap<String, JsonValue>>,
    pub message_uid: Option<String>,
    pub tool_call_uids: Option<ToolCallUids>,
    pub tool_call_uid: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct BatchAppendResult {
    pub outcomes: Vec<RowOutcome>,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RowUids {
    pub message_uid: Option<String>,
    pub tool_call_uids: Option<ToolCallUids>,
    pub tool_call_uid: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct BatchAppendProgress {
    pub outcomes: Vec<RowOutcome>,
    pub uids: Vec<RowUids>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct HeldMessage {
    pub role: String,
    pub content: JsonValue,
    pub tool_call_id: Option<String>,
    pub tool_calls: Vec<JsonValue>,
    pub timestamp: Option<f64>,
    pub row_id: Option<MessageId>,
    pub persisted: bool,
    pub db_row_snapshot: Option<String>,
    pub message_uid: Option<String>,
    pub absorbed_row_ids: Vec<MessageId>,
    pub merged_durable_rows: i64,
    pub retired_durable_rows: Vec<HeldMessage>,
    pub tool_call_ids: Vec<JsonValue>,
    pub own_row: bool,
    pub retired_row: bool,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct HeldCoverage {
    pub covered_ids: Vec<MessageId>,
    pub unresolved: Vec<HeldMessage>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceResult {
    pub rows: Vec<RowStamp>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CompactionResult {
    pub active_count: i64,
    pub rows: Vec<RowStamp>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PrunedRowChange {
    pub original: HeldMessage,
    pub replacement: NewMessage,
    pub before: NewMessage,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PruneRewriteResult {
    pub rewritten: i64,
    pub snapshots: Vec<Option<String>>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Watermark {
    pub last_active: Option<MessageId>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct MessageRecord {
    pub id: MessageId,
    pub role: String,
    pub content: JsonValue,
    pub timestamp: f64,
    pub tool_calls: Vec<JsonValue>,
    pub tool_name: Option<String>,
    pub tool_call_id: Option<String>,
    pub display_kind: Option<String>,
    pub compressed_summary: bool,
    pub visibility: RowVisibility,
    pub api_content: Option<String>,
    pub display_metadata: Option<HashMap<String, JsonValue>>,
    pub platform_message_id: Option<String>,
    pub observed: bool,
    pub effect_disposition: Option<String>,
    pub finish_reason: Option<String>,
    pub reasoning: Option<String>,
    pub reasoning_content: Option<String>,
    pub reasoning_details: Option<JsonValue>,
    pub codex_reasoning_items: Option<JsonValue>,
    pub codex_message_items: Option<JsonValue>,
    pub message_uid: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct MessageStorageState {
    pub session_id: SessionId,
    pub visibility: RowVisibility,
    pub superseded: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub emoji: String,
    pub author: String,
    pub at: f64,
    pub seen: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct UnseenReaction {
    pub row_id: MessageId,
    pub role: String,
    pub emoji: String,
    pub text: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CompressionCooldown {
    pub until: f64,
    pub error: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CooldownSnapshot {
    pub present: bool,
    pub until: Option<f64>,
    pub error: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationRequest {
    pub view: TranscriptView,
    pub include_lineage: bool,
    pub repair_alternation: bool,
    pub include_row_ids: bool,
}
impl Default for ConversationRequest {
    fn default() -> Self {
        Self {
            view: TranscriptView::Active,
            include_lineage: false,
            repair_alternation: false,
            include_row_ids: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationMessage {
    pub role: String,
    pub content: JsonValue,
    pub db_row_snapshot: Option<String>,
    pub row_id: Option<MessageId>,
    pub message_uid: Option<String>,
    pub tool_call_uids: Option<JsonValue>,
    pub tool_call_uid: Option<String>,
    pub absorbed_message_uids: Vec<String>,
    pub api_content: Option<String>,
    pub display_kind: Option<String>,
    pub display_metadata: Option<HashMap<String, JsonValue>>,
    pub data_use: Vec<String>,
    pub compressed_summary: bool,
    pub timestamp: Option<f64>,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub effect_disposition: Option<String>,
    pub tool_calls: Option<Vec<JsonValue>>,
    pub message_id: Option<String>,
    pub observed: bool,
    pub finish_reason: Option<String>,
    pub reasoning: Option<String>,
    pub reasoning_content: Option<String>,
    pub reasoning_details: Option<JsonValue>,
    pub codex_reasoning_items: Option<JsonValue>,
    pub codex_message_items: Option<JsonValue>,
    pub absorbed_row_ids: Vec<MessageId>,
    pub merged_turn_prefix: Option<String>,
    pub merged_durable_rows: Option<i64>,
    pub unnamed_durable_rows: Option<i64>,
    pub retired_durable_rows: Option<JsonValue>,
    pub db_persisted: bool,
    pub projected_orphan: bool,
    pub _tool_call_uid_stored: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ResumeConversations {
    pub model: Vec<ConversationMessage>,
    pub display: Vec<ConversationMessage>,
    pub ancestor_prefix: Option<Vec<ConversationMessage>>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationRevision {
    pub lineage_ids: Vec<SessionId>,
    pub active_count: i64,
    pub max_active_id: i64,
    pub transcript_revision: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct AnchoredWindow {
    pub window: Vec<MessageRecord>,
    pub before: i64,
    pub after: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct AnchoredView {
    pub window: Vec<MessageRecord>,
    pub before: i64,
    pub after: i64,
    pub bookend_start: Vec<MessageRecord>,
    pub bookend_end: Vec<MessageRecord>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PrUrlHit {
    pub session_id: SessionId,
    pub content: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationPeer {
    pub session_key: String,
    pub source: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DelegationDelivery {
    pub content: String,
    pub metadata: HashMap<String, JsonValue>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerPurgeReport {
    pub dry_run: bool,
    pub rows_affected: i64,
    pub row_ids: Vec<MessageId>,
    pub backup_path: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RewindPlan {
    pub target_row_id: MessageId,
    pub expected_active_ids: Vec<MessageId>,
    pub expected_target_content: JsonValue,
    pub scaffold: Option<HashMap<String, JsonValue>>,
    pub prefix: Vec<HashMap<String, JsonValue>>,
    pub durable_prefix: Vec<HashMap<String, JsonValue>>,
    pub live_view: HashMap<String, JsonValue>,
    pub live_text: Option<String>,
    pub durable_user: Vec<i64>,
    pub user_ordinal: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct UserTurnRewind {
    pub prefix: Vec<HashMap<String, JsonValue>>,
    pub live_view: HashMap<String, JsonValue>,
    pub live_text: String,
    pub rewound_count: i64,
    pub turns_undone: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptCursor {
    pub position: i64,
    pub durable_id: MessageId,
    pub lineage_tag: String,
    pub view: TranscriptView,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptRead {
    pub view: TranscriptView,
    pub limit: Option<i64>,
    pub offset: i64,
    pub latest: bool,
    pub after_id: Option<MessageId>,
    pub before_cursor: Option<TranscriptCursor>,
    pub include_lineage: bool,
    pub tool_preview_chars: Option<i64>,
    pub extra_whole_tool_names: HashSet<String>,
}
impl Default for TranscriptRead {
    fn default() -> Self {
        Self {
            view: TranscriptView::Active,
            limit: Default::default(),
            offset: 0,
            latest: false,
            after_id: Default::default(),
            before_cursor: Default::default(),
            include_lineage: false,
            tool_preview_chars: Default::default(),
            extra_whole_tool_names: Default::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptRow {
    pub id: MessageId,
    pub session_id: SessionId,
    pub role: String,
    pub content: JsonValue,
    pub timestamp: f64,
    pub visibility: RowVisibility,
    pub tool_call_id: Option<String>,
    pub tool_calls: Option<JsonValue>,
    pub tool_name: Option<String>,
    pub effect_disposition: Option<String>,
    pub token_count: Option<i64>,
    pub finish_reason: Option<String>,
    pub reasoning: Option<String>,
    pub reasoning_content: Option<String>,
    pub reasoning_details: Option<String>,
    pub codex_reasoning_items: Option<String>,
    pub codex_message_items: Option<String>,
    pub platform_message_id: Option<String>,
    pub observed: bool,
    pub compressed_summary: bool,
    pub api_content: Option<String>,
    pub display_kind: Option<String>,
    pub display_metadata: Option<HashMap<String, JsonValue>>,
    pub message_uid: Option<String>,
    pub absorbed_message_uids: Option<String>,
    pub tool_call_uids: Option<String>,
    pub tool_call_uid: Option<String>,
    pub content_truncated: bool,
    pub content_bytes: Option<i64>,
    pub content_chars: Option<i64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptPage {
    pub rows: Vec<TranscriptRow>,
    pub has_more: bool,
    pub next_cursor: Option<TranscriptCursor>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineEntry {
    pub row_id: MessageId,
    pub preview: String,
    pub timestamp: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionTimeline {
    pub entries: Vec<TimelineEntry>,
    pub limit: i64,
    pub after_row_id: i64,
    pub returned: i64,
    pub total: i64,
    pub has_more: bool,
    pub next_cursor: Option<i64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PromptPage {
    pub messages: Vec<TranscriptRow>,
    pub row_id: MessageId,
    pub limit: i64,
    pub returned: i64,
    pub offset: i64,
    pub total: i64,
    pub has_older: bool,
    pub has_newer: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PagedMessage {
    pub message: ConversationMessage,
    pub position: i64,
    pub durable_id: MessageId,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SegmentPage {
    pub messages: Vec<PagedMessage>,
    pub full: bool,
    pub edge: Option<(i64, i64)>,
    pub start: Option<i64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct AppendBatchOptions {
    pub turn_lease_holder: Option<String>,
    pub chunk_rows: Option<i64>,
    pub turn_lease_ttl_seconds: f64,
}
impl Default for AppendBatchOptions {
    fn default() -> Self {
        Self {
            turn_lease_holder: Default::default(),
            chunk_rows: Default::default(),
            turn_lease_ttl_seconds: 300.0,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct RecordToolAttemptOptions {
    pub message_uid: String,
    pub call_id: String,
    pub call_uid: String,
    pub attempt_uid: String,
    pub turn_lease_holder: String,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RewindUserTurnOptions {
    pub warm_history: Option<Vec<HashMap<String, JsonValue>>>,
    pub require_retryable: bool,
    pub require_composite: bool,
    pub adopt_row_ids: bool,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CompactOptions {
    pub watermark: Option<Watermark>,
    pub carried_tail_count: i64,
    pub lock_holder: Option<String>,
    pub model_config_patch: Option<HashMap<String, JsonValue>>,
    pub carried: Vec<HeldMessage>,
    pub coverage: Option<HeldCoverage>,
    pub held_for_cas: Option<Vec<HeldMessage>>,
    pub system_prompt: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RewritePrunedRowsOptions {
    pub model_config_patch: Option<HashMap<String, JsonValue>>,
    pub turn_lease_holder: Option<String>,
    pub turn_lease_ttl_seconds: f64,
}
impl Default for RewritePrunedRowsOptions {
    fn default() -> Self {
        Self {
            model_config_patch: Default::default(),
            turn_lease_holder: Default::default(),
            turn_lease_ttl_seconds: 300.0,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SetLatestMatchingMessageDisplayKindOptions {
    pub role: String,
    pub content: String,
    pub display_kind: Option<String>,
    pub display_metadata: Option<HashMap<String, JsonValue>>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ReadAnchoredViewOptions {
    pub window: i64,
    pub bookend: i64,
    pub keep_roles: Option<Vec<String>>,
    pub exclude_rewound: bool,
}
impl Default for ReadAnchoredViewOptions {
    fn default() -> Self {
        Self {
            window: 5,
            bookend: 3,
            keep_roles: Default::default(),
            exclude_rewound: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct ReadPromptPageOptions {
    pub limit: i64,
    pub tool_preview_chars: Option<i64>,
    pub extra_whole_tool_names: HashSet<String>,
}
impl Default for ReadPromptPageOptions {
    fn default() -> Self {
        Self {
            limit: 120,
            tool_preview_chars: Default::default(),
            extra_whole_tool_names: Default::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct LatestRowIdOptions {
    pub role: String,
    pub offset: i64,
    pub require_text: bool,
}
impl Default for LatestRowIdOptions {
    fn default() -> Self {
        Self {
            role: "user".to_owned(),
            offset: 0,
            require_text: true,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PlanUserTurnRewindOptions {
    pub warm_history: Option<Vec<HashMap<String, JsonValue>>>,
    pub require_retryable: bool,
    pub require_composite: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptSegmentPageOptions {
    pub latest: bool,
    pub after: Option<(i64, i64)>,
    pub count: i64,
    pub inclusive: bool,
}
pub trait MessageRepository {
    type Error;
    fn append(
        &self,
        session_id: SessionId,
        message: NewMessage,
        turn_lease_holder: Option<String>,
        turn_lease_ttl_seconds: f64,
    ) -> Result<MessageId, Self::Error>;
    fn append_batch(
        &self,
        session_id: SessionId,
        messages: Vec<NewMessage>,
        options: AppendBatchOptions,
    ) -> Result<BatchAppendResult, Self::Error>;
    fn record_tool_attempt(
        &self,
        session_id: SessionId,
        options: RecordToolAttemptOptions,
    ) -> Result<bool, Self::Error>;
    fn tool_attempt_counts(
        &self,
        session_id: SessionId,
        message_uid: String,
    ) -> Result<HashMap<String, i64>, Self::Error>;
    fn append_delegation_delivery(
        &self,
        session_id: SessionId,
        delivery: DelegationDelivery,
    ) -> Result<MessageId, Self::Error>;
    fn append_completion_note(
        &self,
        session_id: SessionId,
        admission_id: String,
        content: String,
        display_kind: String,
        metadata: HashMap<String, JsonValue>,
    ) -> Result<MessageId, Self::Error>;
    fn replace_transcript(
        &self,
        session_id: SessionId,
        messages: Vec<NewMessage>,
        mode: ReplaceMode,
        reject_active_turn_lease: bool,
    ) -> Result<ReplaceResult, Self::Error>;
    fn clear_transcript(&self, session_id: SessionId) -> Result<(), Self::Error>;
    fn rewind_user_turn(
        &self,
        session_id: SessionId,
        user_ordinal: i64,
        options: RewindUserTurnOptions,
    ) -> Result<UserTurnRewind, Self::Error>;
    fn retain_refused_turn_for_display(
        &self,
        session_id: SessionId,
        notice: String,
        boundary_row_id: Option<MessageId>,
    ) -> Result<bool, Self::Error>;
    fn compact(
        &self,
        session_id: SessionId,
        replacement: Vec<NewMessage>,
        options: CompactOptions,
    ) -> Result<CompactionResult, Self::Error>;
    fn rewrite_pruned_rows(
        &self,
        session_id: SessionId,
        changes: Vec<PrunedRowChange>,
        options: RewritePrunedRowsOptions,
    ) -> Result<PruneRewriteResult, Self::Error>;
    fn purge_stale_tool_call_markers(
        &self,
        dry_run: bool,
        backup: bool,
    ) -> Result<MarkerPurgeReport, Self::Error>;
    fn set_user_message_content(
        &self,
        session_id: SessionId,
        message_id: MessageId,
        content: JsonValue,
        display_metadata: Option<HashMap<String, JsonValue>>,
    ) -> Result<bool, Self::Error>;
    fn deactivate_message(
        &self,
        session_id: SessionId,
        message_id: MessageId,
    ) -> Result<bool, Self::Error>;
    fn deactivate_messages_by_display_kind(
        &self,
        session_id: SessionId,
        display_kind: String,
    ) -> Result<i64, Self::Error>;
    fn pending_reply_holds(
        &self,
        session_id: SessionId,
    ) -> Result<Vec<(String, String)>, Self::Error>;
    fn settle_reply_visibility(
        &self,
        session_id: SessionId,
        message_id: Option<MessageId>,
        turn_id: String,
        hidden: bool,
    ) -> Result<bool, Self::Error>;
    fn set_latest_matching_message_display_kind(
        &self,
        session_id: SessionId,
        options: SetLatestMatchingMessageDisplayKindOptions,
    ) -> Result<bool, Self::Error>;
    fn merge_message_display_metadata(
        &self,
        session_id: SessionId,
        message_id: MessageId,
        display_kind: Option<String>,
        display_metadata: Option<HashMap<String, JsonValue>>,
    ) -> Result<bool, Self::Error>;
    fn set_latest_user_api_content(
        &self,
        session_id: SessionId,
        content: JsonValue,
        api_content: String,
    ) -> Result<bool, Self::Error>;
    fn set_message_api_content(
        &self,
        session_id: SessionId,
        message_id: MessageId,
        content: JsonValue,
        api_content: String,
    ) -> Result<bool, Self::Error>;
    fn record_compression_cooldown(
        &self,
        session_id: SessionId,
        until: f64,
        error: Option<String>,
    ) -> Result<(), Self::Error>;
    fn clear_compression_cooldown(&self, session_id: SessionId) -> Result<(), Self::Error>;
    fn restore_compression_cooldown(
        &self,
        session_id: SessionId,
        snapshot: CooldownSnapshot,
    ) -> Result<(), Self::Error>;
    fn set_reaction(
        &self,
        session_id: SessionId,
        message_id: MessageId,
        emoji: Option<String>,
        author: String,
    ) -> Result<Option<Vec<Reaction>>, Self::Error>;
    fn take_unseen_reactions(
        &self,
        session_id: SessionId,
        author: String,
    ) -> Result<Vec<UnseenReaction>, Self::Error>;
    fn read_transcript(
        &self,
        session_id: SessionId,
        request: TranscriptRead,
    ) -> Result<Vec<TranscriptRow>, Self::Error>;
    fn read_transcript_page(
        &self,
        session_id: SessionId,
        request: TranscriptRead,
    ) -> Result<TranscriptPage, Self::Error>;
    fn active_message_ids(&self, session_id: SessionId) -> Result<Vec<MessageId>, Self::Error>;
    fn active_watermark(&self, session_id: SessionId) -> Result<Watermark, Self::Error>;
    fn count_all(&self) -> Result<i64, Self::Error>;
    fn display_count(&self, session_id: SessionId) -> Result<i64, Self::Error>;
    fn conversation_revision(
        &self,
        session_id: SessionId,
        include_lineage: bool,
    ) -> Result<ConversationRevision, Self::Error>;
    fn read_conversation(
        &self,
        session_id: SessionId,
        request: ConversationRequest,
    ) -> Result<Vec<ConversationMessage>, Self::Error>;
    fn read_resume_conversations(
        &self,
        session_id: SessionId,
    ) -> Result<ResumeConversations, Self::Error>;
    fn read_resume_with_prefix(
        &self,
        session_id: SessionId,
    ) -> Result<ResumeConversations, Self::Error>;
    fn assert_resume_safe(
        &self,
        session_id: SessionId,
        max_messages: i64,
        tip_only: bool,
    ) -> Result<i64, Self::Error>;
    fn nearest_recall_id(
        &self,
        session_id: SessionId,
        anchor: MessageId,
    ) -> Result<Option<MessageId>, Self::Error>;
    fn read_around(
        &self,
        session_id: SessionId,
        anchor: MessageId,
        window: i64,
        exclude_rewound: bool,
    ) -> Result<AnchoredWindow, Self::Error>;
    fn read_anchored_view(
        &self,
        session_id: SessionId,
        anchor: MessageId,
        options: ReadAnchoredViewOptions,
    ) -> Result<AnchoredView, Self::Error>;
    fn find_pr_url_hits(&self, session_ids: Vec<SessionId>) -> Result<Vec<PrUrlHit>, Self::Error>;
    fn latest_todo_result(
        &self,
        session_id: SessionId,
        max_chars: i64,
    ) -> Result<Option<String>, Self::Error>;
    fn read_session_timeline(
        &self,
        session_id: SessionId,
        limit: i64,
        after_row_id: i64,
    ) -> Result<SessionTimeline, Self::Error>;
    fn read_later_prompts(
        &self,
        session_id: SessionId,
        message_id: MessageId,
        limit: i64,
    ) -> Result<Vec<MessageRecord>, Self::Error>;
    fn read_prompt_page(
        &self,
        session_id: SessionId,
        row_id: MessageId,
        options: ReadPromptPageOptions,
    ) -> Result<Option<PromptPage>, Self::Error>;
    fn read_display_message(
        &self,
        session_id: SessionId,
        message_id: MessageId,
        include_lineage: bool,
    ) -> Result<Option<TranscriptRow>, Self::Error>;
    fn latest_conversation_role(
        &self,
        session_id: SessionId,
    ) -> Result<Option<String>, Self::Error>;
    fn latest_dialogue_message(&self, session_id: SessionId)
        -> Result<Option<String>, Self::Error>;
    fn message_storage_state(
        &self,
        message_id: MessageId,
    ) -> Result<Option<MessageStorageState>, Self::Error>;
    fn latest_row_id(
        &self,
        session_id: SessionId,
        options: LatestRowIdOptions,
    ) -> Result<Option<MessageId>, Self::Error>;
    fn message_role(
        &self,
        session_id: SessionId,
        message_id: MessageId,
    ) -> Result<Option<String>, Self::Error>;
    fn resolve_active_row_id(
        &self,
        session_id: SessionId,
        message_id: MessageId,
    ) -> Result<Option<MessageId>, Self::Error>;
    fn rewritten_held_row_ids(
        &self,
        session_id: SessionId,
        held: Vec<HeldMessage>,
    ) -> Result<Vec<MessageId>, Self::Error>;
    fn plan_user_turn_rewind(
        &self,
        session_id: SessionId,
        user_ordinal: i64,
        options: PlanUserTurnRewindOptions,
    ) -> Result<RewindPlan, Self::Error>;
    fn has_platform_message_id(
        &self,
        session_id: SessionId,
        platform_message_id: String,
    ) -> Result<bool, Self::Error>;
    fn has_gateway_input_owner(
        &self,
        session_id: SessionId,
        owner: String,
    ) -> Result<bool, Self::Error>;
    fn gateway_input_owner_row(
        &self,
        session_id: SessionId,
        owner: String,
    ) -> Result<Option<MessageId>, Self::Error>;
    fn latest_conversation_boundary(
        &self,
        peer: ConversationPeer,
    ) -> Result<Option<i64>, Self::Error>;
    fn read_compression_cooldown(
        &self,
        session_id: SessionId,
        at: f64,
    ) -> Result<Option<CompressionCooldown>, Self::Error>;
    fn read_compression_cooldown_snapshot(
        &self,
        session_id: SessionId,
    ) -> Result<CooldownSnapshot, Self::Error>;
    fn terminal_tool_call_payloads(
        &self,
        since_ts: f64,
    ) -> Result<Vec<(String, String)>, Self::Error>;
    fn blocked_tool_result_payloads(
        &self,
        since_ts: f64,
    ) -> Result<Vec<BlockedToolPayload>, Self::Error>;
    fn has_any_message(&self) -> Result<bool, Self::Error>;
    fn spillover_reference_rows(&self) -> Result<Vec<ReferencePair>, Self::Error>;
    fn read_snapshot(&self, pinned_only: bool) -> Result<ReadCheck, Self::Error>;
    fn display_index_complete(&self, session_id: SessionId) -> Result<bool, Self::Error>;
    fn ensure_display_index(&self, session_id: SessionId) -> Result<bool, Self::Error>;
    fn display_generations(
        &self,
        session_id: SessionId,
        lineage_ids: Vec<SessionId>,
    ) -> Result<Vec<PagedMessage>, Self::Error>;
    fn transcript_segment_page(
        &self,
        session_id: SessionId,
        options: TranscriptSegmentPageOptions,
    ) -> Result<SegmentPage, Self::Error>;
    fn transcript_handoff_rows(
        &self,
        shown_ids: Vec<MessageId>,
        segment_ids: Vec<SessionId>,
    ) -> Result<HashMap<MessageId, Vec<TranscriptRow>>, Self::Error>;
    fn transcript_handoffs_shown_before(
        &self,
        session_id: SessionId,
        before: i64,
        handoffs: Vec<(Option<String>, JsonValue)>,
    ) -> Result<Vec<TranscriptRow>, Self::Error>;
    fn transcript_tool_calls_before(
        &self,
        segment_ids: Vec<SessionId>,
        before_id: MessageId,
        limit: i64,
    ) -> Result<Vec<ReferencePair>, Self::Error>;
    fn transcript_cursor_state(
        &self,
        session_id: SessionId,
        through_id: MessageId,
        lineage_ids: Vec<SessionId>,
    ) -> Result<(i64, i64, i64), Self::Error>;
}
pub struct ReadCheck {
    pub check: Box<dyn Fn() -> bool>,
    pub pinned: bool,
}
pub type ReferencePair = (Option<String>, Option<String>);
pub type BlockedToolPayload = (String, String, Option<String>, Option<String>);
pub type PreviewFamily = (
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);
pub const TOOL_PREVIEW_ENVELOPE_FAMILIES: &[PreviewFamily] = &[
    (
        &["terminal", "execute_code"],
        &["output", "stdout", "stderr"],
        &[
            "exit_code",
            "success",
            "ok",
            "status",
            "duration_s",
            "duration_seconds",
        ],
    ),
    (
        &["read_file"],
        &["content"],
        &[
            "total_lines",
            "file_size",
            "path",
            "truncated",
            "next_offset",
            "is_binary",
        ],
    ),
    (
        &["search_files", "browser_snapshot"],
        &["matches_text", "snapshot"],
        &["total_count", "count", "truncated", "url", "title"],
    ),
];
pub(super) fn truthy(v: &JsonValue) -> bool {
    match v {
        JsonValue::Null => false,
        JsonValue::Bool(b) => *b,
        JsonValue::Number(n) => n.as_f64() != Some(0.0),
        JsonValue::String(s) => !s.is_empty(),
        JsonValue::Array(a) => !a.is_empty(),
        JsonValue::Object(m) => !m.is_empty(),
    }
}
fn decoded(v: &JsonValue) -> JsonValue {
    match v.as_str() {
        Some(s) => serde_json::from_str(s).unwrap_or_default(),
        None => v.clone(),
    }
}
fn strings(v: &JsonValue) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}
impl NewMessage {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.role.is_empty() {
            return Err("NewMessage.role must be non-empty");
        }
        if self.merged_durable_rows < 0 || self.unnamed_durable_rows < 0 {
            return Err("negative durable count");
        }
        if self.absorbed_row_ids.iter().any(|id| id.0 <= 0) {
            return Err("invalid absorbed row id");
        }
        Ok(())
    }
    pub fn from_live(m: &JsonValue) -> Result<Self, &'static str> {
        let obj = m.as_object().ok_or("expected message object")?;
        let s = |k: &str| m[k].as_str().map(str::to_owned);
        let col = |k: &str| obj.get(&format!("_{k}")).unwrap_or(&m[k]);
        let optional = |k: &str| obj.get(k).filter(|v| !v.is_null()).cloned();
        let count = |k: &str| m[k].as_i64().unwrap_or_default().max(0);
        let value = Self {
            role: obj
                .get("role")
                .map_or(Some("unknown"), JsonValue::as_str)
                .ok_or("expected role")?
                .to_owned(),
            content: m["content"].clone(),
            timestamp: m["timestamp"].as_f64(),
            tool_calls: decoded(&m["tool_calls"])
                .as_array()
                .cloned()
                .unwrap_or_default(),
            tool_name: s("tool_name"),
            tool_call_id: s("tool_call_id"),
            display_kind: s("display_kind"),
            compressed_summary: truthy(&m["_compressed_summary"]),
            api_content: s("api_content"),
            display_metadata: serde_json::from_value(m["display_metadata"].clone()).ok(),
            platform_message_id: s("platform_message_id")
                .filter(|id| !id.is_empty())
                .or_else(|| s("message_id").filter(|id| !id.is_empty())),
            observed: truthy(&m["observed"]),
            effect_disposition: s("effect_disposition"),
            finish_reason: s("finish_reason"),
            reasoning: s("reasoning"),
            reasoning_content: s("reasoning_content"),
            reasoning_details: optional("reasoning_details"),
            codex_reasoning_items: optional("codex_reasoning_items"),
            codex_message_items: optional("codex_message_items"),
            repair_target: m["_row_id"].as_i64().map(MessageId),
            db_row_snapshot: s("_db_row_snapshot"),
            message_uid: s("message_uid").filter(|id| !id.is_empty()),
            absorbed_message_uids: strings(&decoded(col("absorbed_message_uids"))),
            tool_call_uids: serde_json::from_value(decoded(col("tool_call_uids"))).ok(),
            tool_call_uid: col("tool_call_uid")
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            token_count: m["token_count"].as_i64(),
            data_use: strings(&m["data_use"]),
            merged_durable_rows: count("_merged_durable_rows"),
            unnamed_durable_rows: count("_unnamed_durable_rows"),
            absorbed_row_ids: m["_absorbed_row_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(JsonValue::as_i64)
                .filter(|i| *i > 0)
                .map(MessageId)
                .collect(),
            restored_from_store: m["_restored_from_store"] == true,
            tool_write_retry: m["_tool_write_retry"] == true,
        };
        value.validate()?;
        Ok(value)
    }
}
impl RowOutcome {
    pub fn as_row_annotation(&self) -> JsonValue {
        json!({"_row_id":self.id.0,"timestamp":self.timestamp,"_db_row_snapshot":self.db_row_snapshot,"_canonical_row":self.canonical_row,"message_uid":self.message_uid,"_tool_call_uids":self.tool_call_uids,"_tool_call_uid":self.tool_call_uid})
    }
}
impl BatchAppendResult {
    pub fn inserted(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|o| o.disposition == RowDisposition::Appended)
            .count()
    }
}
impl ReplaceResult {
    pub fn survivor_ids(&self) -> Vec<MessageId> {
        self.rows.iter().map(|r| r.id).collect()
    }
}
impl CompactionResult {
    pub fn row_ids(&self) -> Vec<MessageId> {
        self.rows.iter().map(|r| r.id).collect()
    }
    pub fn row_snapshots(&self) -> Vec<Option<String>> {
        self.rows
            .iter()
            .map(|r| r.db_row_snapshot.clone())
            .collect()
    }
}
impl HeldMessage {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.role.is_empty()
            || self.row_id.is_some_and(|id| id.0 <= 0)
            || self.merged_durable_rows < 0
        {
            return Err("invalid held message");
        }
        self.retired_durable_rows
            .iter()
            .try_for_each(Self::validate)
    }
}
impl HeldCoverage {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.covered_ids.iter().any(|id| id.0 <= 0) {
            return Err("invalid coverage id");
        }
        self.unresolved.iter().try_for_each(HeldMessage::validate)
    }
}
impl CooldownSnapshot {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.present && (self.until.is_some() || self.error.is_some()) {
            return Err("an absent snapshot cannot carry stored fields");
        }
        Ok(())
    }
}
impl ConversationRevision {
    pub fn as_tuple(&self) -> (&[SessionId], i64, i64, i64) {
        (
            &self.lineage_ids,
            self.active_count,
            self.max_active_id,
            self.transcript_revision,
        )
    }
}
impl DelegationDelivery {
    pub fn identity(&self) -> Result<(JsonValue, JsonValue), &'static str> {
        let id = self
            .metadata
            .get("delegation_id")
            .filter(|v| truthy(v))
            .ok_or("delegation_id required")?;
        Ok((
            id.clone(),
            self.metadata
                .get("delivery_notice")
                .cloned()
                .unwrap_or_else(|| json!("")),
        ))
    }
}
pub enum StampResult<'a> {
    Replace(&'a ReplaceResult),
    Append(&'a BatchAppendResult),
    Progress(&'a BatchAppendProgress),
}
fn update(m: &mut JsonValue, v: JsonValue) {
    if let (Some(m), JsonValue::Object(values)) = (m.as_object_mut(), v) {
        m.extend(values.into_iter().filter(|(_, v)| !v.is_null()))
    }
}
pub fn stamp_live(messages: &mut [JsonValue], result: Option<StampResult<'_>>) {
    for m in messages.iter_mut().filter_map(JsonValue::as_object_mut) {
        m.remove("_canonical_row");
    }
    let outcomes = match result {
        None => return,
        Some(StampResult::Replace(r)) => {
            for (m, row) in messages.iter_mut().zip(&r.rows) {
                update(
                    m,
                    json!({"_row_id":row.id.0,"message_uid":(!row.message_uid.is_empty()).then_some(&row.message_uid)}),
                );
                if row.db_row_snapshot.is_some() {
                    update(
                        m,
                        json!({"timestamp":row.timestamp,"_db_row_snapshot":row.db_row_snapshot,"_tool_call_uid":row.tool_call_uid,"_tool_call_uids":row.tool_call_uids}),
                    );
                }
            }
            return;
        }
        Some(StampResult::Append(r)) => &r.outcomes,
        Some(StampResult::Progress(r)) => {
            for (m, u) in messages.iter_mut().zip(&r.uids) {
                update(
                    m,
                    json!({"message_uid":u.message_uid,"_tool_call_uid":u.tool_call_uid,"_tool_call_uids":u.tool_call_uids}),
                );
            }
            &r.outcomes
        }
    };
    for (m, o) in messages.iter_mut().zip(outcomes) {
        update(m, o.as_row_annotation())
    }
}
const CURSOR_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const INVALID_CURSOR: &str = "invalid transcript cursor";
impl TranscriptCursor {
    pub fn lineage_tag_for(root: &str) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(root.as_bytes()))[..32].to_owned()
    }
    pub fn for_lineage(
        position: i64,
        durable_id: MessageId,
        view: TranscriptView,
        root: &str,
    ) -> Result<Self, &'static str> {
        let c = Self {
            position,
            durable_id,
            view,
            lineage_tag: Self::lineage_tag_for(root),
        };
        c.validate()?;
        Ok(c)
    }
    pub fn matches_lineage(&self, ids: &[SessionId]) -> bool {
        ids.iter()
            .any(|id| Self::lineage_tag_for(&id.0) == self.lineage_tag)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.position <= 0
            || self.durable_id.0 <= 0
            || self.lineage_tag.len() != 32
            || !self
                .lineage_tag
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        {
            return Err(INVALID_CURSOR);
        }
        Ok(())
    }
    pub fn encode(&self) -> Result<String, &'static str> {
        self.validate()?;
        let raw = json!([
            "m1",
            self.position,
            self.durable_id.0,
            self.view.as_str(),
            self.lineage_tag
        ])
        .to_string();
        let mut token = String::new();
        let (mut bits, mut count) = (0u16, 0);
        for byte in raw.bytes() {
            bits = (bits << 8) | u16::from(byte);
            count += 8;
            while count >= 6 {
                count -= 6;
                token.push(char::from(CURSOR_ALPHABET[((bits >> count) & 63) as usize]));
            }
        }
        if count != 0 {
            token.push(char::from(
                CURSOR_ALPHABET[((bits << (6 - count)) & 63) as usize],
            ));
        }
        Ok(token)
    }
    pub fn decode(token: &str) -> Result<Self, &'static str> {
        if token.is_empty() || token.len() > 512 {
            return Err(INVALID_CURSOR);
        }
        let mut raw = Vec::new();
        let (mut bits, mut count) = (0u16, 0);
        for byte in token.trim_end_matches('=').bytes() {
            let val = CURSOR_ALPHABET
                .iter()
                .position(|&b| b == byte)
                .ok_or(INVALID_CURSOR)?;
            bits = (bits << 6) | val as u16;
            count += 6;
            if count >= 8 {
                count -= 8;
                raw.push((bits >> count) as u8)
            }
        }
        if count >= 6 {
            return Err(INVALID_CURSOR);
        }
        let (version, position, id, view, lineage_tag): (String, i64, i64, String, String) =
            serde_json::from_slice(&raw).map_err(|_| INVALID_CURSOR)?;
        if version != "m1" {
            return Err(INVALID_CURSOR);
        }
        let view = match view.as_str() {
            "display" => TranscriptView::Display,
            "active" => TranscriptView::Active,
            "all" => TranscriptView::All,
            _ => return Err(INVALID_CURSOR),
        };
        let c = Self {
            position,
            durable_id: MessageId(id),
            view,
            lineage_tag,
        };
        c.validate()?;
        Ok(c)
    }
}
impl TranscriptRead {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.after_id.is_some()
            && (self.latest
                || self.offset != 0
                || self.view == TranscriptView::Display
                || self.include_lineage)
        {
            return Err("incompatible after_id paging");
        }
        if let Some(c) = &self.before_cursor {
            c.validate()?;
            if self.offset != 0 || self.after_id.is_some() || !self.latest || c.view != self.view {
                return Err("incompatible before_cursor paging");
            }
        }
        if self.tool_preview_chars.is_some_and(|n| n <= 0) {
            return Err("tool_preview_chars must be positive");
        }
        Ok(())
    }
}
impl TranscriptRow {
    pub fn as_wire_row(&self) -> JsonValue {
        let mut row = json!({});
        row["id"] = json!(self.id.0);
        row["session_id"] = json!(self.session_id.0);
        row["role"] = json!(self.role);
        row["content"] = json!(self.content);
        row["tool_call_id"] = json!(self.tool_call_id);
        row["tool_calls"] = json!(self.tool_calls);
        row["tool_name"] = json!(self.tool_name);
        row["effect_disposition"] = json!(self.effect_disposition);
        row["timestamp"] = json!(self.timestamp);
        row["token_count"] = json!(self.token_count);
        row["finish_reason"] = json!(self.finish_reason);
        row["reasoning"] = json!(self.reasoning);
        row["reasoning_content"] = json!(self.reasoning_content);
        row["reasoning_details"] = json!(self.reasoning_details);
        row["codex_reasoning_items"] = json!(self.codex_reasoning_items);
        row["codex_message_items"] = json!(self.codex_message_items);
        row["platform_message_id"] = json!(self.platform_message_id);
        row["observed"] = json!(i64::from(self.observed));
        row["active"] = json!(i64::from(self.visibility == RowVisibility::Active));
        row["compacted"] = json!(i64::from(
            self.visibility == RowVisibility::CompactionArchived
        ));
        row["api_content"] = json!(self.api_content);
        row["display_kind"] = json!(self.display_kind);
        row["display_metadata"] = json!(self.display_metadata);
        row["message_uid"] = json!(self.message_uid);
        row["absorbed_message_uids"] = json!(self.absorbed_message_uids);
        row["tool_call_uids"] = json!(self.tool_call_uids);
        row["tool_call_uid"] = json!(self.tool_call_uid);
        if self.compressed_summary {
            row["_compressed_summary"] = json!(true)
        }
        if self.content_truncated {
            row["content_truncated"] = json!(true);
            if let Some(n) = self.content_bytes {
                row["content_bytes"] = json!(n)
            }
            if let Some(n) = self.content_chars {
                row["content_chars"] = json!(n)
            }
        }
        row
    }
}
impl ConversationMessage {
    pub fn as_openai_message(&self) -> JsonValue {
        let mut row = json!({"role":self.role,"content":self.content});
        if self.db_persisted {
            row[DB_PERSISTED_MARKER_KEY] = json!(true)
        }
        for (key, value) in [
            ("_projected_orphan", json!(self.projected_orphan)),
            ("_db_row_snapshot", json!(self.db_row_snapshot)),
            ("_row_id", json!(self.row_id.map(|id| id.0))),
            ("message_uid", json!(self.message_uid)),
            ("_tool_call_uids", json!(self.tool_call_uids)),
            ("_absorbed_message_uids", json!(self.absorbed_message_uids)),
            ("api_content", json!(self.api_content)),
            ("display_kind", json!(self.display_kind)),
            ("display_metadata", json!(self.display_metadata)),
            ("data_use", json!(self.data_use)),
            ("_compressed_summary", json!(self.compressed_summary)),
            ("timestamp", json!(self.timestamp)),
            ("tool_call_id", json!(self.tool_call_id)),
            ("tool_name", json!(self.tool_name)),
            ("effect_disposition", json!(self.effect_disposition)),
            ("tool_calls", json!(self.tool_calls)),
            ("message_id", json!(self.message_id)),
            ("observed", json!(self.observed)),
            ("finish_reason", json!(self.finish_reason)),
            ("reasoning", json!(self.reasoning)),
            ("reasoning_content", json!(self.reasoning_content)),
            ("reasoning_details", json!(self.reasoning_details)),
            ("codex_reasoning_items", json!(self.codex_reasoning_items)),
            ("codex_message_items", json!(self.codex_message_items)),
            ("_tool_call_uid", json!(self.tool_call_uid)),
            (
                "_absorbed_row_ids",
                json!(self
                    .absorbed_row_ids
                    .iter()
                    .map(|id| id.0)
                    .collect::<Vec<_>>()),
            ),
            ("_merged_turn_prefix", json!(self.merged_turn_prefix)),
            ("_merged_durable_rows", json!(self.merged_durable_rows)),
            ("_unnamed_durable_rows", json!(self.unnamed_durable_rows)),
            ("_retired_durable_rows", json!(self.retired_durable_rows)),
        ] {
            if truthy(&value)
                || (!value.is_null()
                    && matches!(
                        key,
                        "reasoning_content"
                            | "reasoning_details"
                            | "codex_reasoning_items"
                            | "codex_message_items"
                    ))
            {
                row[key] = value
            }
        }
        row
    }
    pub fn from_openai_message(m: &JsonValue) -> Result<Self, &'static str> {
        let map = m.as_object().ok_or("expected object")?;
        if map.get(DB_PERSISTED_MARKER_KEY).is_some_and(|v| *v != true) {
            return Err("a present born-durable marker must be True");
        }
        let mut result = Self {
            role: m["role"].as_str().ok_or("expected role")?.to_owned(),
            content: m["content"].clone(),
            db_persisted: map.contains_key(DB_PERSISTED_MARKER_KEY),
            ..Default::default()
        };
        let mut after_identity = false;
        for (k, v) in map {
            match k.as_str() {
                "role" | "content" | DB_PERSISTED_MARKER_KEY => continue,
                "_projected_orphan" => result.projected_orphan = truthy(v),
                "_db_row_snapshot" => {
                    result.db_row_snapshot =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "_row_id" => result.row_id = v.as_i64().map(MessageId),
                "message_uid" => {
                    result.message_uid =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "_tool_call_uids" => {
                    result.tool_call_uids =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "_absorbed_message_uids" => {
                    after_identity = true;
                    result.absorbed_message_uids =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "api_content" => {
                    after_identity = true;
                    result.api_content =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "display_kind" => {
                    after_identity = true;
                    result.display_kind =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "display_metadata" => {
                    after_identity = true;
                    result.display_metadata =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "data_use" => {
                    after_identity = true;
                    result.data_use =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "_compressed_summary" => {
                    after_identity = true;
                    result.compressed_summary = truthy(v)
                }
                "timestamp" => {
                    after_identity = true;
                    result.timestamp =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "tool_call_id" => {
                    after_identity = true;
                    result.tool_call_id =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "tool_name" => {
                    after_identity = true;
                    result.tool_name =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "effect_disposition" => {
                    after_identity = true;
                    result.effect_disposition =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "tool_calls" => {
                    after_identity = true;
                    result.tool_calls =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "message_id" => {
                    after_identity = true;
                    result.message_id =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "observed" => {
                    after_identity = true;
                    result.observed = truthy(v)
                }
                "finish_reason" => {
                    after_identity = true;
                    result.finish_reason =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "reasoning" => {
                    after_identity = true;
                    result.reasoning =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "reasoning_content" => {
                    after_identity = true;
                    result.reasoning_content =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "reasoning_details" => {
                    after_identity = true;
                    result.reasoning_details =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "codex_reasoning_items" => {
                    after_identity = true;
                    result.codex_reasoning_items =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "codex_message_items" => {
                    after_identity = true;
                    result.codex_message_items =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "_tool_call_uid" => {
                    result._tool_call_uid_stored = !after_identity;
                    result.tool_call_uid =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "_absorbed_row_ids" => {
                    result.absorbed_row_ids = serde_json::from_value::<Vec<i64>>(v.clone())
                        .map_err(|_| "invalid row ids")?
                        .into_iter()
                        .map(MessageId)
                        .collect()
                }
                "_merged_turn_prefix" => {
                    result.merged_turn_prefix =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "_merged_durable_rows" => {
                    result.merged_durable_rows =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "_unnamed_durable_rows" => {
                    result.unnamed_durable_rows =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                "_retired_durable_rows" => {
                    result.retired_durable_rows =
                        serde_json::from_value(v.clone()).map_err(|_| "invalid replay field")?
                }
                _ => return Err("unknown replay projection key"),
            }
        }
        Ok(result)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeTooLarge {
    pub message_count: i64,
    pub limit: i64,
    pub scope: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindTargetUnavailable;
impl Default for ConversationMessage {
    fn default() -> Self {
        Self {
            role: Default::default(),
            content: Default::default(),
            db_row_snapshot: Default::default(),
            row_id: Default::default(),
            message_uid: Default::default(),
            tool_call_uids: Default::default(),
            tool_call_uid: Default::default(),
            absorbed_message_uids: Default::default(),
            api_content: Default::default(),
            display_kind: Default::default(),
            display_metadata: Default::default(),
            data_use: Default::default(),
            compressed_summary: Default::default(),
            timestamp: Default::default(),
            tool_call_id: Default::default(),
            tool_name: Default::default(),
            effect_disposition: Default::default(),
            tool_calls: Default::default(),
            message_id: Default::default(),
            observed: Default::default(),
            finish_reason: Default::default(),
            reasoning: Default::default(),
            reasoning_content: Default::default(),
            reasoning_details: Default::default(),
            codex_reasoning_items: Default::default(),
            codex_message_items: Default::default(),
            absorbed_row_ids: Default::default(),
            merged_turn_prefix: Default::default(),
            merged_durable_rows: Default::default(),
            unnamed_durable_rows: Default::default(),
            retired_durable_rows: Default::default(),
            db_persisted: true,
            projected_orphan: Default::default(),
            _tool_call_uid_stored: Default::default(),
        }
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RowStamp {
        id [one MessageId],
        timestamp,
        db_row_snapshot,
        message_uid,
        tool_call_uids => null,
        tool_call_uid => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RowUids {
        message_uid => null,
        tool_call_uids => null,
        tool_call_uid => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PruneRewriteResult {
        rewritten,
        snapshots,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Watermark {
        last_active [optional MessageId],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Reaction {
        emoji,
        author,
        at,
        seen => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    UnseenReaction {
        row_id [one MessageId],
        role,
        emoji,
        text,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    CompressionCooldown {
        until,
        error,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ConversationMessage {
        role,
        content,
        db_row_snapshot => null,
        row_id [optional MessageId] => null,
        message_uid => null,
        tool_call_uids => null,
        tool_call_uid => null,
        absorbed_message_uids => [],
        api_content => null,
        display_kind => null,
        display_metadata => null,
        data_use => [],
        compressed_summary => false,
        timestamp => null,
        tool_call_id => null,
        tool_name => null,
        effect_disposition => null,
        tool_calls => null,
        message_id => null,
        observed => false,
        finish_reason => null,
        reasoning => null,
        reasoning_content => null,
        reasoning_details => null,
        codex_reasoning_items => null,
        codex_message_items => null,
        absorbed_row_ids [many MessageId] => [],
        merged_turn_prefix => null,
        merged_durable_rows => null,
        unnamed_durable_rows => null,
        retired_durable_rows => null,
        db_persisted => true,
        projected_orphan => false,
        _tool_call_uid_stored => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ConversationRevision {
        lineage_ids [many SessionId],
        active_count,
        max_active_id,
        transcript_revision,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PrUrlHit {
        session_id [one SessionId],
        content,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ConversationPeer {
        session_key,
        source,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    MarkerPurgeReport {
        dry_run,
        rows_affected,
        row_ids [many MessageId],
        backup_path,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RewindPlan {
        target_row_id [one MessageId],
        expected_active_ids [many MessageId],
        expected_target_content,
        scaffold,
        prefix,
        durable_prefix,
        live_view,
        live_text,
        durable_user,
        user_ordinal,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    UserTurnRewind {
        prefix,
        live_view,
        live_text,
        rewound_count,
        turns_undone,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    TimelineEntry {
        row_id [one MessageId],
        preview,
        timestamp,
    }
}

crate::native::records::labels! {
    TranscriptView {
        Active => "active",
        Display => "display",
        All => "all",
    }
}

crate::native::records::labels! {
    ReplaceMode {
        Destructive => "destructive",
        PreserveExistingArchive => "preserve_existing_archive",
        ArchiveDropped => "archive_dropped",
    }
}

crate::native::records::labels! {
    RowDisposition {
        Appended => "appended",
        Repaired => "repaired",
        Adopted => "adopted",
    }
}

crate::native::inputs::fields! {
    Message {
        content,
    }
    Metadata {
        delegation_id,
        delivery_notice => "",
    }
}

pub const CURSOR_MAX_CHARS: usize = 512;

crate::native::inputs::required! {
    Message {
        role,
    }
    Metadata {
        delegation_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Message {
        tool_call_uid ["_tool_call_uid"],
    }
}

crate::native::inputs::edits! {
    Message {
        pop_canonical_row remove ["_canonical_row"] => null,
    }
}

crate::native::inputs::assign! {
    Fields {
        set_tool_call_uid_stored ["_tool_call_uid_stored"],
    }
    Message {
        set_message_uid ["message_uid"],
        set_row_id ["_row_id"],
        set_tool_call_uid ["_tool_call_uid"],
        set_tool_call_uids ["_tool_call_uids"],
    }
    Out {
        set_compressed_summary ["_compressed_summary"] => true,
        set_content_bytes ["content_bytes"],
        set_content_chars ["content_chars"],
        set_content_truncated ["content_truncated"] => true,
        set_tool_call_uid ["_tool_call_uid"],
    }
}

crate::native::inputs::checks! {
    Metadata {
        has_delegation_id ["delegation_id"] truthy,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn replay_round_trip_preserves_empty_reasoning() {
        let input = json!({"role":"assistant","content":null,"_db_persisted":true,"_row_id":4,"reasoning_content":"","reasoning_details":[],"_absorbed_row_ids":[1,2]});
        let msg = ConversationMessage::from_openai_message(&input).unwrap();
        assert_eq!(msg.as_openai_message(), input);
        assert!(ConversationMessage::from_openai_message(
            &json!({"role":"assistant","unknown":true})
        )
        .is_err());
        assert!(ConversationMessage::from_openai_message(
            &json!({"role":"user","_db_persisted":false})
        )
        .is_err());
    }
    use super::*;
    #[test]
    fn cursor_matches_reference_and_enforces_view() {
        let c = TranscriptCursor::for_lineage(1, MessageId(7), TranscriptView::Display, "root")
            .unwrap();
        let token = "WyJtMSIsMSw3LCJkaXNwbGF5IiwiNDgxMzQ5NGQxMzdlMTYzMWJiYTMwMWQ1YWNhYjZlN2IiXQ";
        assert_eq!(c.encode().unwrap(), token);
        assert_eq!(TranscriptCursor::decode(token).unwrap(), c);
        assert!(c.matches_lineage(&["root".into()]));
        assert!(TranscriptCursor::decode("%%%%").is_err());
        assert!(
            TranscriptCursor::for_lineage(0, MessageId(1), TranscriptView::Active, "r").is_err()
        );
        let mut q = TranscriptRead {
            latest: true,
            before_cursor: Some(c),
            ..Default::default()
        };
        assert!(q.validate().is_err());
        q.view = TranscriptView::Display;
        assert!(q.validate().is_ok());
    }
    #[test]
    fn live_row_rejects_invalid_ids() {
        let n=NewMessage::from_live(&json!({"role":"assistant","tool_calls":"[1]","tool_call_uid":"fallback","_tool_call_uid":null,"_absorbed_row_ids":[1,-1,true,0],"message_id":"p","_restored_from_store":1})).unwrap();
        assert_eq!(n.tool_calls, vec![json!(1)]);
        assert_eq!(n.tool_call_uid, None);
        assert_eq!(n.absorbed_row_ids, vec![MessageId(1)]);
        assert!(!n.restored_from_store);
        assert_eq!(n.platform_message_id.as_deref(), Some("p"));
    }
    #[test]
    fn partial_append_keeps_retry_identity() {
        let mut m = [json!({"_canonical_row":1}), json!({"_canonical_row":2})];
        let p = BatchAppendProgress {
            uids: vec![
                RowUids::default(),
                RowUids {
                    message_uid: Some("retry".into()),
                    ..Default::default()
                },
            ],
            outcomes: vec![RowOutcome {
                id: MessageId(5),
                disposition: RowDisposition::Appended,
                timestamp: 1.,
                db_row_snapshot: "s".into(),
                canonical_row: None,
                message_uid: None,
                tool_call_uid: None,
                tool_call_uids: None,
            }],
        };
        stamp_live(&mut m, Some(StampResult::Progress(&p)));
        assert_eq!(m[0]["_row_id"], 5);
        assert_eq!(m[1], json!({"message_uid":"retry"}));
    }
}
