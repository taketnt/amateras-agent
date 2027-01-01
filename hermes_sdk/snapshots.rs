//! Owned event snapshots. Snapshot payloads contain public, redacted data only.
use serde_json::Value;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloseReason {
    Shutdown,
    NewSession,
    Expired,
    Closed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeltaKind {
    Text,
    Reasoning,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SteerStage {
    BeforeRequest,
    AfterTools,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenReason {
    Create,
    Resume,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ModelOutput {
    pub response_text: String,
    pub session_id: String,
    pub model: String,
    pub platform: String,
    pub turn_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub tool_name: String,
    pub args: Value,
    pub task_id: Option<String>,
    pub session_id: Option<String>,
    pub tool_call_id: Option<String>,
    pub turn_id: Option<String>,
    pub api_request_id: Option<String>,
    pub conversation_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TracedCall {
    pub base: Call,
    pub middleware_trace: Option<Vec<Value>>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ToolProposed {
    pub base: TracedCall,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ToolStarted {
    pub base: TracedCall,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ToolFinished {
    pub base: TracedCall,
    pub result: Value,
    pub duration_ms: Option<f64>,
    pub status: Option<String>,
    pub error_type: Option<String>,
    pub error_message: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResultReady {
    pub base: Call,
    pub result: Value,
    pub duration_ms: Option<f64>,
    pub status: Option<String>,
    pub error_type: Option<String>,
    pub error_message: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalOutput {
    pub command: String,
    pub output: String,
    pub returncode: Option<i64>,
    pub env_type: Option<String>,
    pub task_id: Option<String>,
    pub tool_call_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub turn_id: Option<String>,
    pub model: Option<String>,
    pub platform: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TurnInput {
    pub base: Turn,
    pub user_message: Value,
    pub conversation_history: Vec<Value>,
    pub is_first_turn: bool,
    pub parent_session_id: Option<String>,
    pub sender_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TurnReply {
    pub base: Turn,
    pub user_message: Value,
    pub assistant_response: String,
    pub conversation_history: Vec<Value>,
    pub review_signals: Option<Value>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub iteration: i64,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub surface: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct StreamStarted {
    pub base: Stream,
}
#[derive(Clone, Debug, PartialEq)]
pub struct StreamDelta {
    pub base: Stream,
    pub kind: DeltaKind,
    pub delta: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct StreamEnded {
    pub base: Stream,
    pub final_text: String,
    pub finished: bool,
    pub error: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct InterimMessage {
    pub base: Stream,
    pub text: String,
    pub already_streamed: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SteerDrained {
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub platform: Option<String>,
    pub text: String,
    pub stage: SteerStage,
}
#[derive(Clone, Debug, PartialEq)]
pub struct VerifyStop {
    pub session_id: Option<String>,
    pub platform: Option<String>,
    pub model: Option<String>,
    pub coding: bool,
    pub attempt: i64,
    pub final_response: String,
    pub changed_paths: Vec<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Attempt {
    pub base: Turn,
    pub base_url: Option<String>,
    pub api_request_id: Option<String>,
    pub provider: String,
    pub api_mode: Option<String>,
    pub api_call_count: i64,
    pub started_at: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ApiSending {
    pub base: Attempt,
    pub user_message: Value,
    pub conversation_history: Vec<Value>,
    pub retry_count: i64,
    pub request_messages: Vec<Value>,
    pub system_prompt: Value,
    pub message_count: i64,
    pub tool_count: i64,
    pub approx_input_tokens: i64,
    pub request_char_count: i64,
    pub max_tokens: Option<i64>,
    pub middleware_trace: Option<Vec<Value>>,
    pub request_preview: Option<Value>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ApiReceived {
    pub base: Attempt,
    pub ended_at: f64,
    pub first_chunk_at: Option<f64>,
    pub api_duration: f64,
    pub finish_reason: Option<String>,
    pub message_count: i64,
    pub response_model: Option<String>,
    pub response_preview: Option<Value>,
    pub usage: Option<Value>,
    pub context_length: Option<i64>,
    pub assistant_message: Value,
    pub assistant_content_chars: i64,
    pub assistant_tool_call_count: i64,
    pub moa_references: Value,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ApiFailed {
    pub base: Attempt,
    pub ended_at: f64,
    pub api_duration: f64,
    pub status_code: Option<i64>,
    pub retry_count: Option<i64>,
    pub max_retries: Option<i64>,
    pub retryable: Option<bool>,
    pub reason: Option<String>,
    pub error: Value,
    pub request_preview: Option<Value>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Aux {
    pub base: Attempt,
    pub aux_task: String,
    pub retry_count: i64,
    pub streaming: bool,
    pub message_count: i64,
    pub plugin_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct AuxSending {
    pub base: Aux,
    pub request_messages: Vec<Value>,
    pub system_prompt: Value,
    pub tool_count: i64,
    pub approx_input_tokens: i64,
    pub request_char_count: i64,
    pub max_tokens: Option<i64>,
    pub request_preview: Option<Value>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct AuxFinished {
    pub base: Aux,
    pub ended_at: f64,
    pub api_duration: f64,
    pub error: Option<String>,
    pub error_type: Option<String>,
    pub finish_reason: Option<String>,
    pub response_model: Option<String>,
    pub usage: Option<Value>,
    pub response_preview: Option<Value>,
    pub assistant_content_chars: i64,
    pub assistant_tool_call_count: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ClassifyFailure {
    pub provider: String,
    pub model: String,
    pub status_code: Option<i64>,
    pub error_type: String,
    pub error_code: String,
    pub message: String,
    pub body_preview: Value,
    pub approx_tokens: i64,
    pub context_length: i64,
    pub num_messages: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionStarted {
    pub session_id: Option<String>,
    pub model: String,
    pub platform: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TurnEnded {
    pub base: Turn,
    pub completed: Option<bool>,
    pub failed: Option<bool>,
    pub interrupted: Option<bool>,
    pub turn_exit_reason: Option<String>,
    pub reason: Option<String>,
    pub failure_class: Option<String>,
    pub failure_retryable: Option<bool>,
    pub failure_resets_at: Option<f64>,
    pub failure_attempts: Option<i64>,
    pub conversation_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct InterruptedCleanup {
    pub base: TurnEnded,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionClosing {
    pub session_id: Option<String>,
    pub platform: String,
    pub reason: Option<CloseReason>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionReset {
    pub base: SessionClosing,
    pub old_session_id: Option<String>,
    pub new_session_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionsDeleted {
    pub session_id: String,
    pub reason: String,
    pub profile: Option<String>,
    pub deleted_ids: Option<Vec<String>>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionOpened {
    pub session_id: String,
    pub platform: String,
    pub reason: OpenReason,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SkillChanged {
    pub action: String,
    pub skill_name: String,
    pub provenance: Value,
    pub task_id: Option<String>,
    pub session_id: Option<String>,
    pub use_count: Option<i64>,
    pub reused: Option<bool>,
    pub reuse_after_patch: Option<bool>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    pub parent_session_id: Option<String>,
    pub parent_turn_id: Option<String>,
    pub child_session_id: Option<String>,
    pub child_role: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ChildRequested {
    pub base: Child,
    pub parent_subagent_id: Option<String>,
    pub child_subagent_id: String,
    pub child_goal: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ChildFinished {
    pub base: Child,
    pub child_summary: Value,
    pub child_status: Option<String>,
    pub tool_call_history: Vec<Value>,
    pub duration_ms: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Compacted {
    pub session_id: String,
    pub old_session_id: Option<String>,
    pub kind: Option<String>,
    pub reason: Option<String>,
    pub before_tokens: Option<i64>,
    pub after_tokens: Option<i64>,
    pub messages_removed: Option<i64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CuratorFinished {
    pub dry_run: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct BackgroundReview {
    pub model: Option<String>,
    pub provider: Option<String>,
    pub routed: bool,
    pub parent_model: Option<String>,
    pub parent_provider: Option<String>,
    pub review_memory: bool,
    pub session_id: Option<String>,
    pub platform: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Snapshot {
    Call(Box<Call>),
    TracedCall(Box<TracedCall>),
    ToolProposed(Box<ToolProposed>),
    ToolStarted(Box<ToolStarted>),
    ToolFinished(Box<ToolFinished>),
    ToolResultReady(Box<ToolResultReady>),
    TerminalOutput(Box<TerminalOutput>),
    Turn(Box<Turn>),
    TurnInput(Box<TurnInput>),
    TurnReply(Box<TurnReply>),
    Stream(Box<Stream>),
    StreamStarted(Box<StreamStarted>),
    StreamDelta(Box<StreamDelta>),
    StreamEnded(Box<StreamEnded>),
    InterimMessage(Box<InterimMessage>),
    SteerDrained(Box<SteerDrained>),
    VerifyStop(Box<VerifyStop>),
    Attempt(Box<Attempt>),
    ApiSending(Box<ApiSending>),
    ApiReceived(Box<ApiReceived>),
    ApiFailed(Box<ApiFailed>),
    Aux(Box<Aux>),
    AuxSending(Box<AuxSending>),
    AuxFinished(Box<AuxFinished>),
    ClassifyFailure(Box<ClassifyFailure>),
    SessionStarted(Box<SessionStarted>),
    TurnEnded(Box<TurnEnded>),
    InterruptedCleanup(Box<InterruptedCleanup>),
    SessionClosing(Box<SessionClosing>),
    SessionReset(Box<SessionReset>),
    SessionsDeleted(Box<SessionsDeleted>),
    SessionOpened(Box<SessionOpened>),
    SkillChanged(Box<SkillChanged>),
    Child(Box<Child>),
    ChildRequested(Box<ChildRequested>),
    ChildFinished(Box<ChildFinished>),
    Compacted(Box<Compacted>),
    CuratorFinished(Box<CuratorFinished>),
    BackgroundReview(Box<BackgroundReview>),
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ModelOutput {
        response_text,
        session_id,
        model,
        platform,
        turn_id,
    }
}
