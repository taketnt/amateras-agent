//! Receipted transcript compaction and publication payloads.
use super::executions::WorkerOperation;
use super::sessions::{RowAnnotation, WorkerAppendResult, WorkerMessage};
use crate::persistence::authority::admissions::Object;
use crate::persistence::core::errors::PersistenceError;
use crate::persistence::core::identity::JsonValue;
use crate::persistence::core::identity::SessionId;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct WorkerCompaction {
    pub messages: Vec<WorkerMessage>,
    pub model_config_patch: Option<Object>,
    pub watermark: Option<i64>,
    pub lock_holder: Option<String>,
    pub tail_count: i64,
    pub carried_messages: Vec<Object>,
    pub covered_ids: Option<Vec<i64>>,
    pub unresolved_held: Option<Vec<Object>>,
    pub held_for_cas: Option<Vec<Object>>,
    pub system_prompt: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerArchiveResult {
    pub value: i64,
    pub annotations: Vec<RowAnnotation>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerCompressionPublication {
    pub child_session_id: SessionId,
    pub source: String,
    pub messages: Vec<WorkerMessage>,
    pub model: Option<String>,
    pub model_config: Option<Object>,
    pub system_prompt: Option<String>,
    pub cwd: Option<String>,
    pub profile_name: Option<String>,
    pub compression_lock_holder: Option<String>,
    pub require_compression_lease: bool,
    pub require_lease_refresh: bool,
    pub lease_ttl_seconds: f64,
    pub watermark: Option<i64>,
    pub watermark_ceiling: Option<i64>,
    pub excluded_tail_ids: Option<Vec<i64>>,
    pub excluded_tail_uids: Option<Vec<String>>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerPublishResult {
    pub parent: SessionId,
    pub session_id: SessionId,
    pub annotations: Vec<RowAnnotation>,
}

pub trait WorkerCompactionVerbs {
    fn compact_transcript(
        &self,
        op: &WorkerOperation,
        compaction: WorkerCompaction,
    ) -> Result<WorkerArchiveResult, PersistenceError>;
    fn publish_compression_child(
        &self,
        op: &WorkerOperation,
        publication: WorkerCompressionPublication,
    ) -> Result<WorkerPublishResult, PersistenceError>;
    fn append_compression_transcript(
        &self,
        op: &WorkerOperation,
        messages: Vec<WorkerMessage>,
        compression_lock_holder: Option<String>,
        turn_lease_holder: Option<String>,
        turn_lease_ttl_seconds: f64,
    ) -> Result<WorkerAppendResult, PersistenceError>;
}
use serde_json::json;
fn rows(messages: &[WorkerMessage]) -> Vec<&Object> {
    messages.iter().map(WorkerMessage::as_wire).collect()
}

impl WorkerCompaction {
    pub fn payload(&self) -> JsonValue {
        let mut body = json!({
"messages":rows(&self.messages),"model_config_patch":self.model_config_patch,
"watermark":self.watermark,"lock_holder":self.lock_holder,"tail_count":self.tail_count,
"carried_messages":self.carried_messages,"covered_ids":self.covered_ids,
"unresolved_held":self.unresolved_held,"held_for_cas":self.held_for_cas});
        if let Some(s) = &self.system_prompt {
            body["system_prompt"] = json!(s)
        }
        body
    }
}

impl WorkerCompressionPublication {
    pub fn new(child_session_id: SessionId, source: String, messages: Vec<WorkerMessage>) -> Self {
        Self {
            child_session_id,
            source,
            messages,
            model: None,
            model_config: None,
            system_prompt: None,
            cwd: None,
            profile_name: None,
            compression_lock_holder: None,
            require_compression_lease: true,
            require_lease_refresh: false,
            lease_ttl_seconds: 300.0,
            watermark: None,
            watermark_ceiling: None,
            excluded_tail_ids: None,
            excluded_tail_uids: None,
        }
    }
    pub fn payload(&self) -> JsonValue {
        let mut body = json!({
"child_session_id":self.child_session_id.0,"source":self.source,"messages":rows(&self.messages),
"model":self.model,"model_config":self.model_config,"system_prompt":self.system_prompt,"cwd":self.cwd,"profile_name":self.profile_name,
"compression_lock_holder":self.compression_lock_holder,"require_compression_lease":self.require_compression_lease,
"require_lease_refresh":self.require_lease_refresh,"lease_ttl_seconds":self.lease_ttl_seconds,
"watermark":self.watermark,"watermark_ceiling":self.watermark_ceiling});
        if let Some(ids) = &self.excluded_tail_ids {
            body["excluded_tail_ids"] = json!(ids)
        }
        if let Some(ids) = &self.excluded_tail_uids {
            body["excluded_tail_uids"] = json!(ids)
        }
        body
    }
}

crate::native::inputs::assign! {
    Body {
        set_excluded_tail_ids ["excluded_tail_ids"],
        set_excluded_tail_uids ["excluded_tail_uids"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn omission_and_null_are_distinct() {
        let mut compact = WorkerCompaction::default();
        let v = compact.payload();
        assert!(v.get("system_prompt").is_none());
        assert_eq!(v.get("covered_ids"), Some(&JsonValue::Null));
        assert_eq!(v["carried_messages"], json!([]));
        compact.system_prompt = Some(String::new());
        assert_eq!(compact.payload()["system_prompt"], "");
    }
    #[test]
    fn lease_and_exclusion_defaults() {
        let mut p = WorkerCompressionPublication::new("child".into(), "tool".into(), vec![]);
        let v = p.payload();
        assert_eq!(v["require_compression_lease"], true);
        assert_eq!(v["lease_ttl_seconds"], 300.);
        assert_eq!(v.get("system_prompt"), Some(&JsonValue::Null));
        assert!(v.get("excluded_tail_ids").is_none());
        p.excluded_tail_ids = Some(vec![]);
        assert_eq!(p.payload()["excluded_tail_ids"], json!([]));
    }
}
