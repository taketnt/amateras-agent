//! Durable delegation dispatch validation and delivery contracts.
use super::executions::WorkerExecutionId;
use super::executions::WorkerOperation;
use crate::persistence::authority::admissions::Object;
pub use crate::persistence::authority::coordination::CompletionDelivery as Delivery;
use crate::persistence::core::errors::PersistenceError;
use crate::persistence::core::identity::JsonValue;
use crate::persistence::core::identity::SessionId;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ProbeRefused {
    PermissionDenied,
    WorkerNotLive,
}

impl ProbeRefused {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PermissionDenied => "permission_denied",
            Self::WorkerNotLive => "worker_not_live",
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum DispatchRefused {
    AdmissionConflict,
    DelegationCapacity,
}

impl DispatchRefused {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AdmissionConflict => "admission_conflict",
            Self::DelegationCapacity => "delegation_capacity",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerDelegationDispatch {
    pub delegation_id: String,
    pub task: Object,
    pub dispatched_at: f64,
    pub session_key: String,
    pub parent_session_id: String,
    pub origin_ui_session_id: String,
    pub origin_session_id: String,
    pub siblings: Option<Vec<Object>>,
    pub refusal_receipt: RefusalReceipt,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerDelegationCompletion {
    pub event: Object,
    pub result: Object,
    pub delivery: Delivery,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerDelegationChild {
    pub delegation_id: String,
    pub entry: Object,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerDelegationClaim {
    pub delegation_id: String,
    pub claim_id: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerDelegationPayload {
    pub payload: JsonValue,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerDelegationView {
    pub delegation_id: String,
    pub origin_session: String,
    pub state: String,
    pub dispatched_at: f64,
    pub completed_at: Option<f64>,
    pub delivery_state: String,
    pub delivery_attempts: i64,
    pub origin_session_id: String,
    pub result: Option<Object>,
}

pub trait WorkerDelegationLedger {
    fn dispatch_delegation(
        &self,
        op: &WorkerOperation,
        dispatch: DelegationInput<WorkerDelegationDispatch>,
        worker_pid: i64,
        worker_birth: f64,
        owner_started_at: Option<i64>,
        probe_refused: Option<ProbeRefused>,
    ) -> Result<Option<DispatchRefused>, PersistenceError>;
    fn complete_delegation(
        &self,
        op: &WorkerOperation,
        completion: DelegationInput<WorkerDelegationCompletion>,
        worker_pid: i64,
        worker_birth: f64,
    ) -> Result<(), PersistenceError>;
    fn record_delegation_child(
        &self,
        op: &WorkerOperation,
        child: DelegationInput<WorkerDelegationChild>,
        worker_pid: i64,
        worker_birth: f64,
    ) -> Result<(), PersistenceError>;
    fn read_delegation(
        &self,
        op: &WorkerOperation,
        delegation_id: DelegationInput<String>,
        worker_pid: i64,
        worker_birth: f64,
    ) -> Result<WorkerDelegationView, PersistenceError>;
    fn claim_delegation_delivery(
        &self,
        op: &WorkerOperation,
        claim: DelegationInput<WorkerDelegationClaim>,
        worker_pid: i64,
        worker_birth: f64,
    ) -> Result<bool, PersistenceError>;
    fn ack_delegation_delivery(
        &self,
        op: &WorkerOperation,
        claim: DelegationInput<WorkerDelegationClaim>,
        worker_pid: i64,
        worker_birth: f64,
    ) -> Result<bool, PersistenceError>;
    fn drop_delegation_delivery(
        &self,
        op: &WorkerOperation,
        claim: DelegationInput<WorkerDelegationClaim>,
        worker_pid: i64,
        worker_birth: f64,
    ) -> Result<bool, PersistenceError>;
    fn defer_delegation_delivery(
        &self,
        op: &WorkerOperation,
        claim: DelegationInput<WorkerDelegationClaim>,
        worker_pid: i64,
        worker_birth: f64,
    ) -> Result<bool, PersistenceError>;
    fn release_delegation_delivery(
        &self,
        op: &WorkerOperation,
        claim: DelegationInput<WorkerDelegationClaim>,
        worker_pid: i64,
        worker_birth: f64,
    ) -> Result<bool, PersistenceError>;
    fn withdraw_delegation(
        &self,
        op: &WorkerOperation,
        delegation_id: DelegationInput<String>,
        worker_pid: i64,
        worker_birth: f64,
    ) -> Result<(), PersistenceError>;
    fn pending_delegation_event(
        &self,
        execution_id: WorkerExecutionId,
        session_id: SessionId,
        delegation_id: String,
    ) -> Result<Option<Object>, PersistenceError>;
}
use super::vocabulary::RECEIPT_PAYLOAD_MAX_BYTES;
use crate::persistence::{
    authority::coordination::{
        DELEGATION_MAX_DURABLE_PENDING, DELEGATION_ROUTE_KEYS, DELEGATION_TASK_KEYS,
    },
    core::{canonical::canonical_dumps, errors::AuthorityRefusal},
};
use serde_json::json;
use std::collections::HashSet;
pub const SHARED_DISPATCH_KEYS: &[&str] = &["goals", "context"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RefusalReceipt {
    #[default]
    Omitted,
    Requested,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DelegationInput<T> {
    Typed(T),
    Raw(WorkerDelegationPayload),
}

pub trait DelegationPayload {
    fn payload(&self) -> JsonValue;
}
pub fn delegation_payload<T: DelegationPayload + ?Sized>(v: &T) -> JsonValue {
    v.payload()
}
impl<T: DelegationPayload> DelegationPayload for DelegationInput<T> {
    fn payload(&self) -> JsonValue {
        match self {
            Self::Typed(v) => v.payload(),
            Self::Raw(v) => v.payload(),
        }
    }
}

impl DelegationPayload for WorkerDelegationPayload {
    fn payload(&self) -> JsonValue {
        self.payload.clone()
    }
}

impl DelegationPayload for str {
    fn payload(&self) -> JsonValue {
        json!({"delegation_id":self})
    }
}

impl DelegationPayload for String {
    fn payload(&self) -> JsonValue {
        self.as_str().payload()
    }
}

impl DelegationPayload for WorkerDelegationClaim {
    fn payload(&self) -> JsonValue {
        json!({"delegation_id":self.delegation_id,"claim_id":self.claim_id})
    }
}

impl DelegationPayload for WorkerDelegationChild {
    fn payload(&self) -> JsonValue {
        json!({"delegation_id":self.delegation_id,"entry":self.entry})
    }
}

impl DelegationPayload for WorkerDelegationCompletion {
    fn payload(&self) -> JsonValue {
        let mut body = json!({"event":self.event,"result":self.result});
        if self.delivery != Delivery::Pending {
            body["delivery"] = json!(self.delivery.as_str())
        }
        body
    }
}

impl DelegationPayload for WorkerDelegationDispatch {
    fn payload(&self) -> JsonValue {
        let mut body = json!({"delegation_id":self.delegation_id,"task":self.task,"dispatched_at":self.dispatched_at,"session_key":self.session_key,"parent_session_id":self.parent_session_id,"origin_ui_session_id":self.origin_ui_session_id,"origin_session_id":self.origin_session_id});
        if let Some(s) = &self.siblings {
            body["siblings"] = json!(s)
        }
        if self.refusal_receipt == RefusalReceipt::Requested {
            body["refusal_receipt"] = json!(true)
        }
        body
    }
}
fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::new("invalid_params")
}
/// Count Python json.dumps with its default ASCII escaping and separator spaces.
fn shared_len(value: &JsonValue) -> usize {
    match value {
        JsonValue::Object(m) => {
            2 + 2 * m.len().saturating_sub(1)
                + m.iter()
                    .map(|(k, v)| quoted_len(k) + 2 + shared_len(v))
                    .sum::<usize>()
        }
        JsonValue::Array(a) => {
            2 + 2 * a.len().saturating_sub(1) + a.iter().map(shared_len).sum::<usize>()
        }
        JsonValue::String(s) => quoted_len(s),
        _ => canonical_dumps(value).len(),
    }
}
fn quoted_len(s: &str) -> usize {
    2 + s
        .chars()
        .map(|ch| match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            ' '..='~' => 1,
            _ => 6 * ch.len_utf16(),
        })
        .sum::<usize>()
}
fn validate_split(units: &[(&str, &Object)], shared: &JsonValue) -> Result<(), AuthorityRefusal> {
    let goals = shared["goals"].as_array().ok_or_else(invalid)?;
    if units.len() > goals.len()
        || units
            .len()
            .saturating_sub(1)
            .saturating_mul(shared_len(shared))
            > RECEIPT_PAYLOAD_MAX_BYTES
    {
        return Err(invalid());
    }
    let mut seen = HashSet::new();
    for (_, task) in units {
        let indexes = task
            .get("task_indexes")
            .and_then(JsonValue::as_array)
            .filter(|a| !a.is_empty())
            .ok_or_else(invalid)?;
        for index in indexes {
            let n = index.as_u64().ok_or_else(invalid)?;
            if n >= goals.len() as u64 || !seen.insert(n) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}
/// Return the primary dispatch first and siblings in receipt order. Validate the
/// complete split and its expansion budget before copying any shared fields.
pub fn dispatch_units(payload: &JsonValue) -> Result<Vec<(String, Object)>, AuthorityRefusal> {
    let p = payload.as_object().ok_or_else(invalid)?;
    let required = ["delegation_id", "task", "dispatched_at"]
        .into_iter()
        .chain(DELEGATION_ROUTE_KEYS.iter().map(|(k, _)| *k));
    if required.clone().any(|k| !p.contains_key(k))
        || p.keys().any(|k| {
            !matches!(k.as_str(), "siblings" | "refusal_receipt")
                && !required.clone().any(|key| key == k)
        })
        || p.get("refusal_receipt").is_some_and(|v| *v != true)
    {
        return Err(invalid());
    }
    let siblings = match p.get("siblings") {
        None => &[][..],
        Some(JsonValue::Array(s)) if s.len() < (DELEGATION_MAX_DURABLE_PENDING as usize) => {
            s.as_slice()
        }
        _ => return Err(invalid()),
    };
    let mut seen = HashSet::new();
    let mut units = Vec::new();
    let mut shared = json!({});
    for (index, item) in std::iter::once(payload).chain(siblings).enumerate() {
        let unit = item.as_object().ok_or_else(invalid)?;
        if index > 0 && unit.len() != 2 {
            return Err(invalid());
        }
        let id = item["delegation_id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.chars().count() <= 512)
            .ok_or_else(invalid)?;
        let task = item["task"].as_object().ok_or_else(invalid)?;
        if task
            .keys()
            .any(|k| !DELEGATION_TASK_KEYS.contains(&k.as_str()))
        {
            return Err(invalid());
        }
        if !seen.insert(id) {
            return Err(AuthorityRefusal::new("admission_conflict"));
        }
        for &key in SHARED_DISPATCH_KEYS {
            if let Some(v) = task.get(key) {
                if index != 0 {
                    return Err(invalid());
                }
                shared[key] = v.clone()
            }
        }
        units.push((id, task));
    }
    if !siblings.is_empty() {
        validate_split(&units, &shared)?
    }
    Ok(units
        .into_iter()
        .map(|(id, task)| {
            let mut task = task.clone();
            for &k in SHARED_DISPATCH_KEYS {
                if let Some(v) = shared.get(k) {
                    task.insert(k.to_owned(), v.clone());
                }
            }
            (id.to_owned(), task)
        })
        .collect())
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorkerDelegationChild {
        delegation_id,
        entry,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorkerDelegationClaim {
        delegation_id,
        claim_id,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorkerDelegationPayload {
        payload,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorkerDelegationView {
        delegation_id,
        origin_session,
        state,
        dispatched_at,
        completed_at,
        delivery_state,
        delivery_attempts,
        origin_session_id,
        result,
    }
}

crate::native::inputs::fields! {
    Payload {
        refusal_receipt => true,
        siblings => [],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Task {
        task_indexes,
    }
}

crate::native::inputs::required! {
    Payload {
        delegation_id,
        task,
    }
    Unit {
        delegation_id,
        task,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Shared {
        goals,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn split() -> JsonValue {
        json!({"delegation_id":"b","task":{"goals":["a","b"],"context":"共通","task_indexes":[1]},"session_key":"s","parent_session_id":"p","origin_session_id":"o","origin_ui_session_id":"u","dispatched_at":1,"siblings":[{"delegation_id":"a","task":{"task_indexes":[0]}}]})
    }
    #[test]
    fn large_shared_fields_are_bounded_before_expansion() {
        let mut p = split();
        p["task"]["context"] = json!("日".repeat(13000));
        p["task"]["goals"] = json!(vec![0; 1000]);
        p["siblings"] = JsonValue::Array(
            (1..1000)
                .map(|n| json!({"delegation_id":n.to_string(),"task":{"task_indexes":[n]}}))
                .collect(),
        );
        p["task"]["task_indexes"] = json!([0]);
        assert_eq!(dispatch_units(&p).unwrap_err().reason, "invalid_params");
    }
    #[test]
    fn split_preserves_primary_and_inherits() {
        let rows = dispatch_units(&split()).unwrap();
        assert_eq!(rows[0].0, "b");
        assert_eq!(rows[1].1["context"], "共通");
        assert_eq!(rows[1].1["task_indexes"], json!([0]));
    }
    #[test]
    fn reject_conflict_and_malformed_splits() {
        let mut p = split();
        p["siblings"][0]["delegation_id"] = json!("b");
        assert_eq!(dispatch_units(&p).unwrap_err().reason, "admission_conflict");
        for v in [
            json!([]),
            json!([1]),
            json!([2]),
            json!([false]),
            json!([-1]),
            json!([0, 0]),
        ] {
            let mut p = split();
            p["siblings"][0]["task"]["task_indexes"] = v;
            assert_eq!(dispatch_units(&p).unwrap_err().reason, "invalid_params");
        }
        let mut p = split();
        p["siblings"][0]["task"]["context"] = json!(null);
        assert!(dispatch_units(&p).is_err());
        let mut p = split();
        p["refusal_receipt"] = json!(false);
        assert!(dispatch_units(&p).is_err());
    }
    #[test]
    fn encoded_size_and_pending_delivery() {
        assert_eq!(
            shared_len(&json!({"a":["あ","😀"]})),
            r#"{"a": ["\u3042", "\ud83d\ude00"]}"#.len()
        );
        let mut c = WorkerDelegationCompletion {
            event: Object::new(),
            result: Object::new(),
            delivery: Delivery::Pending,
        };
        assert_eq!(delegation_payload(&c), json!({"event":{},"result":{}}));
        c.delivery = Delivery::Delivered;
        assert_eq!(c.payload()["delivery"], "delivered");
    }
}
