//! Public context-engine interfaces and detached turn observations.
pub use super::ids::{SessionId, TaskId, TurnId};
pub use crate::plugins::context_engine::__init__::{EngineCollector, EngineRegistry};
pub type SnapshotValue = serde_json::Value;
pub type MessageView = serde_json::Map<String, SnapshotValue>;
pub const MEMORY_CONTEXT_MAX_CHARS: usize = 6000;
/// Require forced redaction, including URL credentials, before any length reduction.
pub fn sanitize_memory_context(input: &str, redact: impl FnOnce(&str) -> Option<String>) -> String {
    let Some(clean) = redact(input.trim()) else {
        return "[redacted]".into();
    };
    let count = clean.chars().count();
    if count <= MEMORY_CONTEXT_MAX_CHARS {
        return clean;
    }
    let head: String = clean.chars().take(4000).collect();
    let tail: String = clean.chars().skip(count - 1500).collect();
    format!("{head}\n[{} characters omitted]\n{tail}", count - 5500)
}
pub struct CompactionProgressText(pub String);
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OwnerRole {
    Primary,
    Subagent,
    BackgroundReview,
}
#[derive(Clone)]
pub struct ContextOwner {
    pub session_id: SessionId,
    pub parent_session_id: Option<SessionId>,
    pub role: OwnerRole,
    pub delegate_depth: u32,
}
#[derive(Clone, Default)]
pub struct TurnSnapshot {
    pub messages: Vec<MessageView>,
    pub usage: Option<MessageView>,
    pub turn_id: Option<TurnId>,
    pub task_id: Option<TaskId>,
    pub api_call_count: u64,
    pub interrupted: bool,
    pub failed: bool,
    pub turn_exit_reason: Option<String>,
}
#[derive(Clone)]
pub struct CompactionStarted {
    pub attempt_id: String,
    pub owner: ContextOwner,
    pub trigger: String,
    pub messages: Vec<MessageView>,
    pub approx_tokens: Option<u64>,
    pub focus_topic: Option<String>,
}
pub struct CompactionEnded {
    pub started: CompactionStarted,
    pub committed: bool,
    pub session_id: SessionId,
}
pub trait EngineHost {
    fn owner(&self) -> ContextOwner;
    fn stock_compressor(&self) -> Box<dyn ContextEngine>;
}
pub trait ContextEngine {
    fn name(&self) -> &str;
    fn update_from_response(&mut self, usage: &MessageView);
    fn should_compress(&self, prompt_tokens: Option<u64>) -> bool;
    fn compress(
        &mut self,
        messages: &[MessageView],
        focus: Option<&str>,
    ) -> Result<Vec<MessageView>, String>;
    fn select_context(&self, messages: &[MessageView]) -> Vec<MessageView> {
        messages.to_vec()
    }
    fn on_turn_snapshot(&mut self, _turn: &TurnSnapshot) {}
    fn on_compaction_started(&mut self, _event: &CompactionStarted) {}
    fn on_compaction_ended(&mut self, _event: &CompactionEnded) {}
}
