//! Session writes and transcript row annotations.
use super::executions::WorkerOperation;
use super::receipts::WorkerToolDispatch;
use crate::persistence::authority::admissions::Object;
use crate::persistence::core::errors::PersistenceError;
use crate::persistence::core::identity::JsonValue;
use crate::persistence::core::identity::SessionId;
use crate::persistence::{
    conversation::{
        messages::ToolCallUids,
        sessions::{SessionLifecycleStatus, TitleSource},
    },
    core::identity::MessageId,
};

#[derive(Clone, PartialEq, Debug, Default)]
pub struct TranscriptAppendOptions {
    pub turn_lease_holder: Option<String>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct WorkerSessionCreate {
    pub source: String,
    pub model: Option<String>,
    pub model_config: Option<Object>,
    pub system_prompt: Option<String>,
    pub user_id: Option<String>,
    pub session_key: Option<String>,
    pub chat_id: Option<String>,
    pub chat_type: Option<String>,
    pub thread_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub cwd: Option<String>,
    pub profile_name: Option<String>,
    pub git_repo_root: Option<String>,
    pub origin_json: Option<String>,
    pub display_name: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerTitleResult {
    pub value: bool,
    pub error: Option<String>,
    pub title_candidate: Option<String>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct WorkerActivity {
    pub ts: Option<f64>,
    pub description: Option<String>,
    pub provenance: Option<String>,
    pub turn_started_at: Option<f64>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct RowAnnotation {
    pub row_id: Option<i64>,
    pub timestamp: Option<f64>,
    pub db_row_snapshot: Option<String>,
    pub canonical_row: Option<Object>,
    pub message_uid: Option<String>,
    pub tool_call_uids: Option<ToolCallUids>,
    pub tool_call_uid: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerAppendResult {
    pub count: i64,
    pub annotations: Vec<RowAnnotation>,
}

pub trait WorkerSessionVerbs {
    fn set_session_title(
        &self,
        op: &WorkerOperation,
        title: Option<String>,
        source: TitleSource,
    ) -> Result<WorkerTitleResult, PersistenceError>;
    fn set_session_title_source(
        &self,
        op: &WorkerOperation,
        source: TitleSource,
    ) -> Result<bool, PersistenceError>;
    fn next_session_title(
        &self,
        op: &WorkerOperation,
        base_title: String,
    ) -> Result<String, PersistenceError>;
    fn touch_session_activity(
        &self,
        op: &WorkerOperation,
        activity: WorkerActivity,
    ) -> Result<(), PersistenceError>;
    fn clear_session_activity(&self, op: &WorkerOperation) -> Result<(), PersistenceError>;
    fn set_latest_user_api_content(
        &self,
        op: &WorkerOperation,
        content: JsonValue,
        api_content: String,
    ) -> Result<i64, PersistenceError>;
    fn set_message_api_content(
        &self,
        op: &WorkerOperation,
        row_id: MessageId,
        content: JsonValue,
        api_content: String,
    ) -> Result<i64, PersistenceError>;
    fn set_user_message_content(
        &self,
        op: &WorkerOperation,
        row_id: MessageId,
        content: JsonValue,
        display_metadata: Option<Object>,
    ) -> Result<i64, PersistenceError>;
    fn create_session(
        &self,
        op: &WorkerOperation,
        fields: WorkerSessionCreate,
    ) -> Result<SessionId, PersistenceError>;
    fn end_session(&self, op: &WorkerOperation, end_reason: String)
        -> Result<(), PersistenceError>;
    fn session_lifecycle(
        &self,
        op: &WorkerOperation,
    ) -> Result<SessionLifecycleStatus, PersistenceError>;
    fn set_session_system_prompt(
        &self,
        op: &WorkerOperation,
        system_prompt: Option<String>,
    ) -> Result<(), PersistenceError>;
    fn patch_session_sidecars(
        &self,
        op: &WorkerOperation,
        patch: Object,
    ) -> Result<(), PersistenceError>;
    fn set_session_tool_pin(
        &self,
        op: &WorkerOperation,
        tool_pin: Option<ToolPin>,
    ) -> Result<(), PersistenceError>;
    fn latest_conversation_role(
        &self,
        op: &WorkerOperation,
    ) -> Result<Option<String>, PersistenceError>;
    fn message_role(
        &self,
        op: &WorkerOperation,
        row_id: i64,
    ) -> Result<Option<String>, PersistenceError>;
    fn append_transcript(
        &self,
        op: &WorkerOperation,
        messages: Vec<WorkerMessage>,
        options: TranscriptAppendOptions,
    ) -> Result<WorkerAppendResult, PersistenceError>;
    fn record_tool_dispatch(
        &self,
        op: &WorkerOperation,
        tool_call_id: String,
        tool_name: String,
    ) -> Result<WorkerToolDispatch, PersistenceError>;
}
use super::vocabulary::ROW_ANNOTATION_KEYS;
use serde_json::json;

#[derive(Debug, Clone, PartialEq)]
pub enum ToolPin {
    Settings(Object),
    Names(Vec<String>),
}
/// Keep missing fields distinct from explicit nulls for receipt hashing.

#[derive(Clone, Debug, PartialEq)]
pub struct WorkerMessage(Object);

impl WorkerMessage {
    pub fn from_wire(row: Object) -> Result<Self, &'static str> {
        if !row.get("role").is_some_and(JsonValue::is_string) {
            return Err("role required");
        }
        Ok(Self(row))
    }
    pub fn as_wire(&self) -> &Object {
        &self.0
    }
}

impl RowAnnotation {
    pub fn from_wire(m: &Object) -> Result<Self, serde_json::Error> {
        let value = |i: usize| m.get(ROW_ANNOTATION_KEYS[i]).cloned().unwrap_or_default();
        Ok(Self {
            row_id: serde_json::from_value(value(0))?,
            timestamp: serde_json::from_value(value(1))?,
            db_row_snapshot: serde_json::from_value(value(2))?,
            canonical_row: serde_json::from_value(value(3))?,
            message_uid: serde_json::from_value(value(4))?,
            tool_call_uids: serde_json::from_value(value(5))?,
            tool_call_uid: serde_json::from_value(value(6))?,
        })
    }
    pub fn as_wire(&self) -> Object {
        let values = [
            json!(self.row_id),
            json!(self.timestamp),
            json!(self.db_row_snapshot),
            json!(self.canonical_row),
            json!(self.message_uid),
            json!(self.tool_call_uids),
            json!(self.tool_call_uid),
        ];
        ROW_ANNOTATION_KEYS
            .iter()
            .map(|&k| k.to_string())
            .zip(values)
            .collect()
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorkerTitleResult {
        value,
        error => null,
        title_candidate => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorkerActivity {
        ts,
        description,
        provenance,
        turn_started_at => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RowAnnotation {
        row_id,
        timestamp,
        db_row_snapshot,
        canonical_row,
        message_uid,
        tool_call_uids,
        tool_call_uid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_annotation() {
        let m = json!({"_row_id":33,"_tool_call_uids":{"f":["a","b"]},"_canonical_row":{"content":"再開"},"unknown":true});
        let a = RowAnnotation::from_wire(m.as_object().unwrap()).unwrap();
        let out = a.as_wire();
        assert_eq!(out.len(), 7);
        assert_eq!(out["_row_id"], 33);
        assert_eq!(out["_tool_call_uids"], m["_tool_call_uids"]);
        assert!(out["message_uid"].is_null());
        assert_eq!(a, RowAnnotation::from_wire(&out).unwrap());
    }
}
