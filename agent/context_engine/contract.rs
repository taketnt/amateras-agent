//! Owned JSON snapshots isolate observers from the live conversation.
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerRole {
    Primary,
    Subagent,
    BackgroundReview,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextOwner {
    pub session_id: String,
    pub parent_session_id: Option<String>,
    pub role: OwnerRole,
    pub delegate_depth: usize,
}

#[derive(Clone, Debug, Default)]
pub struct TurnSnapshot {
    pub messages: Vec<Value>,
    pub usage: Option<Value>,
    pub turn_id: Option<String>,
    pub task_id: Option<String>,
    pub api_call_count: usize,
    pub interrupted: bool,
    pub failed: bool,
    pub turn_exit_reason: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CompactionStarted {
    pub attempt_id: String,
    pub owner: ContextOwner,
    pub trigger: String,
    pub messages: Vec<Value>,
    pub approx_tokens: Option<usize>,
    pub focus_topic: Option<String>,
}

#[derive(Debug)]
pub struct CompactionEnded {
    pub started: CompactionStarted,
    pub committed: bool,
    pub session_id: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StockCounts {
    pub prompt: usize,
    pub completion: usize,
    pub total: usize,
    pub compressions: usize,
}

pub trait ContextEngine {
    fn on_turn_snapshot(&self, _turn: &TurnSnapshot) -> Result<(), String> {
        Ok(())
    }
    fn on_compaction_started(&self, _event: &CompactionStarted) -> Result<(), String> {
        Ok(())
    }
    fn on_compaction_ended(&self, _event: &CompactionEnded) -> Result<(), String> {
        Ok(())
    }
    fn on_session_start(
        &self,
        _new_session: &str,
        _reason: &str,
        _previous: &str,
        _platform: &str,
        _conversation: Option<&str>,
    ) -> Result<bool, String> {
        Ok(false)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    TurnSnapshot {
        messages,
        usage,
        turn_id => null,
        task_id => null,
        api_call_count => 0,
        interrupted => false,
        failed => false,
        turn_exit_reason => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    StockCounts {
        prompt,
        completion,
        total,
        compressions,
    }
}

crate::native::records::labels! {
    OwnerRole {
        Primary => "primary",
        Subagent => "subagent",
        BackgroundReview => "background_review",
    }
}

pub const MEMORY_CONTEXT_MAX_CHARS: usize = 6_000;
pub const MEMORY_CONTEXT_HEAD_CHARS: usize = 4_000;
pub const MEMORY_CONTEXT_TAIL_CHARS: usize = 1_500;
