//! Admission checks supplied by the owner and evaluated inside each attempt.
use crate::persistence::core::errors::AuthorityRefusal;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateRefusal {
    pub reason: String,
    pub field: Option<String>,
    pub detail: Option<String>,
}

impl GateRefusal {
    pub fn refusal(&self) -> AuthorityRefusal {
        AuthorityRefusal::with_context(&self.reason, self.field.as_deref(), self.detail.as_deref())
    }
}

#[derive(Clone, Copy, Default)]
pub enum AdmissionGate<'a> {
    #[default]
    Open,
    Refuse(&'a GateRefusal),
    /// Read only in-memory owner state, never the database connection.
    Check(&'a (dyn Fn() -> Option<GateRefusal> + Sync)),
}

pub fn raise_gate(gate: AdmissionGate<'_>) -> Result<(), AuthorityRefusal> {
    match gate {
        AdmissionGate::Open => Ok(()),
        AdmissionGate::Refuse(refusal) => Err(refusal.refusal()),
        AdmissionGate::Check(check) => check().map_or(Ok(()), |r| Err(r.refusal())),
    }
}

use super::vocabulary::STEERING;
use crate::persistence::core::errors::PersistenceError;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
pub type Object = Map<String, Value>;
pub type ResultRow<T> = Result<T, PersistenceError>;
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AdmissionId(pub String);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteerEvidence {
    Consumed,
    NeedsConfirmation,
    Unknown,
}
pub enum Transfer {
    Confirmed(bool),
    Evidence(SteerEvidence),
}
pub type SteerTransfers = HashMap<String, Transfer>;

macro_rules! labels {
 ($name:ident {$($kind:ident=>$wire:literal),+})=>{
 #[derive(Debug,Clone,Copy,PartialEq,Eq,Hash)]
 pub enum $name{$($kind),+}
 impl $name{pub fn as_str(self)->&'static str{match self{$(Self::$kind=>$wire),+}}}
 impl std::str::FromStr for $name{type Err=AuthorityRefusal;
 fn from_str(s:&str)->Result<Self,Self::Err>{match s{$($wire=>Ok(Self::$kind),)+_=>Err(AuthorityRefusal::new("invalid_params"))}}}
 }
}
labels!(AdmissionIntent{Queue=>"queue", Steer=>"steer", Redirect=>"redirect"});
labels!(AdmissionStatus{Queued=>"queued", Started=>"started", Unknown=>"unknown", Terminal=>"terminal"});
labels!(AdmissionOutcome{Completed=>"completed", Interrupted=>"interrupted",Rejected=>"rejected",Failed=>"failed",Cancelled=>"cancelled",Steering=>"steering",Steered=>"steered"});
#[derive(Clone, Debug, PartialEq)]
pub struct AdmissionRecord {
    pub seq: i64,
    pub admission_id: String,
    pub request_id: String,
    pub principal_id: String,
    pub target_session_id: String,
    pub payload: Object,
    pub intent: AdmissionIntent,
    pub status: AdmissionStatus,
    pub outcome: Option<String>,
    pub owner_epoch: Option<i64>,
    pub generation: Option<i64>,
    pub started_at: Option<f64>,
}
pub struct ClaimedAdmission {
    pub record: AdmissionRecord,
    pub transcript_mark: i64,
    pub queued_owner_epoch: Option<i64>,
    pub batch: Vec<ClaimedAdmission>,
}
pub struct AdmissionResult {
    pub record: AdmissionRecord,
    pub result: Option<Object>,
}
pub const WAIT_ROUTE_UNREACHABLE: &str = "route_unreachable";
#[derive(Debug, Clone, PartialEq)]
pub struct HeldWait {
    pub epoch: i64,
    pub generation: i64,
    pub reason: String,
    pub first_observed_at: f64,
    pub deadline_at: f64,
}
#[derive(Debug, Clone, PartialEq)]
pub struct AdmissionWait {
    pub admission_id: String,
    pub owner_epoch: i64,
    pub generation: i64,
    pub reason: String,
    pub first_observed_at: f64,
    pub deadline_at: f64,
    pub claim_status: AdmissionStatus,
}
pub fn wait_values(first: f64, deadline: f64) -> Result<(f64, f64), AuthorityRefusal> {
    if !first.is_finite() || !deadline.is_finite() || deadline < first {
        return Err(AuthorityRefusal::new("invalid_params"));
    }
    Ok((first, deadline))
}
pub fn merged_wait(
    held: Option<&HeldWait>,
    epoch: i64,
    generation: i64,
    first: f64,
    deadline: f64,
) -> Result<HeldWait, AuthorityRefusal> {
    let (mut first_observed_at, mut deadline_at) = wait_values(first, deadline)?;
    if let Some(old) = held.filter(|w| w.epoch == epoch && w.generation == generation) {
        first_observed_at = first_observed_at.min(old.first_observed_at);
        deadline_at = deadline_at.min(old.deadline_at)
    }
    Ok(HeldWait {
        epoch,
        generation,
        first_observed_at,
        deadline_at,
        reason: WAIT_ROUTE_UNREACHABLE.into(),
    })
}
pub fn wait_view(
    id: &str,
    held: Option<&HeldWait>,
    status: AdmissionStatus,
    epoch: Option<i64>,
    generation: Option<i64>,
) -> Option<AdmissionWait> {
    let w = held?;
    if epoch != Some(w.epoch)
        || generation != Some(w.generation)
        || !matches!(status, AdmissionStatus::Started | AdmissionStatus::Unknown)
    {
        return None;
    }
    Some(AdmissionWait {
        admission_id: id.into(),
        owner_epoch: w.epoch,
        generation: w.generation,
        reason: w.reason.clone(),
        first_observed_at: w.first_observed_at,
        deadline_at: w.deadline_at,
        claim_status: status,
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Head<'a> {
    Any,
    Empty,
    Exact(&'a str),
}
pub const ANY_HEAD: Head<'static> = Head::Any;
fn invalid_batch() -> AuthorityRefusal {
    AuthorityRefusal::with_context("invalid_params", Some("batch"), None)
}
pub fn check_batch<'a>(
    head: Head<'_>,
    batch: &'a [String],
) -> Result<&'a [String], AuthorityRefusal> {
    if batch.is_empty() {
        return Ok(batch);
    }
    let Head::Exact(id) = head else {
        return Err(invalid_batch());
    };
    let mut seen = HashSet::new();
    if id.is_empty()
        || batch
            .iter()
            .any(|s| s.is_empty() || s == id || !seen.insert(s))
    {
        return Err(invalid_batch());
    }
    Ok(batch)
}
pub type ReturnedBatch = HashMap<String, Option<i64>>;
pub fn check_return_batch(
    members: &[String],
    batch: Option<&ReturnedBatch>,
) -> Result<(), AuthorityRefusal> {
    if members.iter().collect::<HashSet<_>>() != batch.into_iter().flat_map(|b| b.keys()).collect()
    {
        return Err(invalid_batch());
    }
    Ok(())
}
pub fn steer_replayed(status: AdmissionStatus, outcome: Option<&str>) -> bool {
    status == AdmissionStatus::Terminal && matches!(outcome, Some(STEERING | "steered"))
}
pub struct TurnBoundary {
    pub notice: String,
    pub replace_after: Option<i64>,
    pub display_metadata: Option<Object>,
}
pub enum CapturedOutcome {
    Completed,
    Interrupted,
    Failed,
}
pub struct CapturedResult {
    pub outcome: CapturedOutcome,
    pub result: Object,
}
pub struct QueuedReplacement {
    pub admission_id: String,
}
#[derive(Default)]
pub struct AdmissionHold {
    pub held: bool,
    pub kept: bool,
}
pub struct QueuedFold {
    pub admission_id: String,
    pub skip_ids: HashSet<String>,
}
pub struct ApiTargetClaim {
    pub settings: Object,
    pub client_key: bool,
}
pub enum TranscriptRewrite {
    CarrierRewind {
        session_id: String,
        target_row_id: i64,
        expected_active_ids: Vec<i64>,
        expected_target_content: Value,
    },
    ActiveReplace {
        session_id: String,
        messages: Vec<Object>,
        expected_active_ids: Vec<i64>,
    },
}
pub struct UnheldMedia {
    pub candidates: Vec<Object>,
    pub held: HashSet<String>,
}
pub struct Admit<'a, H> {
    pub epoch: i64,
    pub principal_id: &'a str,
    pub session_id: &'a str,
    pub request_id: &'a str,
    pub payload: &'a Object,
    pub intent: AdmissionIntent,
    pub gate: AdmissionGate<'a>,
    pub replaces: Option<QueuedReplacement>,
    pub supersedes: Option<&'a str>,
    pub api_target: Option<ApiTargetClaim>,
    pub rewrite: Option<TranscriptRewrite>,
    pub hosted: Option<H>,
    pub fold: Option<QueuedFold>,
    pub resumes_hold: bool,
    pub inherits_hold_from: Option<&'a str>,
    pub hold_result: Option<&'a mut AdmissionHold>,
}
pub enum Claim {
    Claimed(Box<ClaimedAdmission>),
    Mismatch,
    Empty,
}
pub enum Settlement {
    Completed,
    Interrupted,
    Rejected,
    Failed,
}
pub struct Settle {
    pub outcome: Settlement,
    pub result: Option<Object>,
    pub transfers: Option<SteerTransfers>,
    pub boundary: Option<TurnBoundary>,
}
pub enum Transition {
    Unknown,
    Terminal,
}
pub enum RetiredKind {
    Media,
    Spillover,
}
pub type AcceptPayload<'a> = Option<&'a dyn Fn(&Object) -> bool>;
pub trait AdmissionRepository {
    type HostedMemberGuard;
    fn admit(
        &self,
        request: Admit<'_, Self::HostedMemberGuard>,
    ) -> ResultRow<(AdmissionRecord, bool)>;
    fn claim(
        &self,
        epoch: i64,
        session: &str,
        gate: AdmissionGate<'_>,
        head: Head<'_>,
        batch: &[String],
    ) -> ResultRow<Claim>;
    fn return_claim(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        queued_epoch: Option<i64>,
        batch: Option<&ReturnedBatch>,
    ) -> ResultRow<AdmissionRecord>;
    fn settle(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        decision: Settle,
    ) -> ResultRow<AdmissionRecord>;
    fn cancel(&self, epoch: i64, id: &str) -> ResultRow<AdmissionRecord>;
    fn hold_queue(
        &self,
        epoch: i64,
        session: &str,
        requests: &[String],
    ) -> ResultRow<HashSet<String>>;
    fn release_queue_hold(&self, epoch: i64, session: &str) -> ResultRow<bool>;
    fn steer(&self, epoch: i64, id: &str, generation: i64) -> ResultRow<(AdmissionRecord, bool)>;
    fn revert_steer(&self, epoch: i64, id: &str, generation: i64) -> ResultRow<bool>;
    fn send_next(&self, epoch: i64, id: &str) -> ResultRow<(AdmissionRecord, bool)>;
    fn mark_unknown(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        transfers: Option<SteerTransfers>,
    ) -> ResultRow<Transition>;
    fn rehome_queued(
        &self,
        epoch: i64,
        old: &str,
        new: &str,
        prefix: &str,
    ) -> ResultRow<Vec<String>>;
    fn retarget_local_automation(
        &self,
        epoch: i64,
        session: &str,
        principal: &str,
        old: &[String],
        new: &str,
    ) -> ResultRow<Vec<String>>;
    fn recover(&self, epoch: i64) -> ResultRow<usize>;
    fn resolve_unknown(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        notice: Option<&str>,
        captured: Option<CapturedResult>,
        owner_settle: bool,
    ) -> ResultRow<AdmissionRecord>;
    fn record_wait(
        &self,
        epoch: i64,
        id: &str,
        generation: i64,
        first: f64,
        deadline: f64,
    ) -> ResultRow<AdmissionWait>;
    fn clear_wait(&self, epoch: i64, id: &str, generation: i64) -> ResultRow<bool>;
    fn compact_api_payloads(&self, ids: &[String]) -> ResultRow<usize>;
    fn unheld_media(
        &self,
        references: &[Object],
        after_id: i64,
        retain_history: bool,
        media_root: &str,
    ) -> ResultRow<UnheldMedia>;
    fn record_retired_media(&self, references: &[Object]) -> ResultRow<()>;
    fn drop_retired_candidates(&self, keys: &[String]) -> ResultRow<()>;
    fn find(
        &self,
        principal: &str,
        session: &str,
        request: &str,
    ) -> ResultRow<Option<AdmissionRecord>>;
    fn r#match(
        &self,
        request: Option<&str>,
        id: Option<&str>,
        principal: Option<&str>,
        session: Option<&str>,
        include_retired: bool,
    ) -> ResultRow<Vec<AdmissionRecord>>;
    fn list(&self, session: &str, pending_only: bool) -> ResultRow<Vec<AdmissionRecord>>;
    fn get(&self, id: &str) -> ResultRow<Option<AdmissionRecord>>;
    fn queue_hold(&self, session: &str) -> ResultRow<HashSet<String>>;
    fn steer_evidence(&self, id: &str) -> ResultRow<Option<SteerEvidence>>;
    fn latest_admission(
        &self,
        session: &str,
        marker: &str,
        accept: AcceptPayload<'_>,
    ) -> ResultRow<Option<AdmissionRecord>>;
    fn admitting(&self, session: &str, identity: &str) -> ResultRow<Option<AdmissionRecord>>;
    fn settled_result(
        &self,
        id: &str,
        epoch: Option<i64>,
        generation: Option<i64>,
    ) -> ResultRow<Option<AdmissionResult>>;
    fn wait(&self, id: &str) -> ResultRow<Option<AdmissionWait>>;
    fn retired_replay(
        &self,
        epoch: i64,
        principal: &str,
        session: &str,
        request: &str,
        payload: &Object,
        intent: AdmissionIntent,
    ) -> ResultRow<Option<AdmissionRecord>>;
    fn pending_targets(
        &self,
        statuses: &HashSet<String>,
        principal: Option<&str>,
    ) -> ResultRow<HashSet<String>>;
    fn list_unknown(&self) -> ResultRow<Vec<AdmissionRecord>>;
    fn has_pending(
        &self,
        sessions: &[String],
        statuses: Option<&HashSet<String>>,
    ) -> ResultRow<bool>;
    fn ledger_busy(&self, session: &str, target: &str) -> ResultRow<bool>;
    fn webhook_ingress_payloads(&self, chat_id: &str) -> ResultRow<Vec<Object>>;
    fn unfinalized_webhook_admissions(&self) -> ResultRow<Vec<String>>;
    fn terminal_ids(&self, ids: &[String]) -> ResultRow<HashSet<String>>;
    fn api_compaction_candidates(&self) -> ResultRow<Vec<String>>;
    fn history_mentions(&self, references: &[Object]) -> ResultRow<(i64, HashSet<String>)>;
    fn settled_media(&self) -> ResultRow<Vec<Vec<Object>>>;
    fn retired_candidates(&self, kind: RetiredKind) -> ResultRow<Vec<(String, Value)>>;
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    GateRefusal {
        reason,
        field => null,
        detail => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    TurnBoundary {
        notice,
        replace_after => null,
        display_metadata => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    QueuedReplacement {
        admission_id,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    AdmissionHold {
        held => false,
        kept => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    QueuedFold {
        admission_id,
        skip_ids,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ApiTargetClaim {
        settings,
        client_key,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct CarrierRewind {
        session_id: String,
        target_row_id: i64,
        expected_active_ids: Vec<i64>,
        expected_target_content: serde_json::Value,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ActiveReplace {
        session_id: String,
        messages: Vec<std::collections::BTreeMap<String, serde_json::Value>>,
        expected_active_ids: Vec<i64>,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    UnheldMedia {
        candidates,
        held,
    }
}

crate::native::records::labels! {
    pub enum AnyHead {
        AnyHead => "any_head",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_deferred_gate_is_rechecked_per_write_attempt() {
        let closed = AtomicBool::new(false);
        let refusal = GateRefusal {
            reason: "draining".into(),
            field: None,
            detail: None,
        };
        let check = || closed.load(Ordering::Acquire).then(|| refusal.clone());
        let gate = AdmissionGate::Check(&check);
        assert!(raise_gate(gate).is_ok());
        closed.store(true, Ordering::Release);
        assert_eq!(
            raise_gate(gate),
            raise_gate(AdmissionGate::Refuse(&refusal))
        );
        assert_eq!(raise_gate(gate).unwrap_err().reason, "draining");
        assert!(raise_gate(AdmissionGate::Open).is_ok());
    }

    #[test]
    fn retry_cannot_extend_the_same_wait() {
        let first = merged_wait(None, 7, 2, 5.0, 10.0).unwrap();
        let retry = merged_wait(Some(&first), 7, 2, 8.0, 15.0).unwrap();
        assert_eq!(retry, first);
        let next = merged_wait(Some(&first), 7, 3, 8.0, 15.0).unwrap();
        assert_eq!(next.deadline_at, 15.0);
        assert!(wait_values(f64::NAN, 2.0).is_err());
        assert!(wait_values(3.0, 2.0).is_err());
        assert!(wait_values(1.0, f64::INFINITY).is_err());
        assert!(wait_view(
            "a",
            Some(&first),
            AdmissionStatus::Unknown,
            Some(7),
            Some(2)
        )
        .is_some());
        for (s, e, g) in [
            (AdmissionStatus::Terminal, 7, 2),
            (AdmissionStatus::Started, 8, 2),
            (AdmissionStatus::Unknown, 7, 3),
        ] {
            assert!(wait_view("a", Some(&first), s, Some(e), Some(g)).is_none())
        }
    }
    #[test]
    fn claim_batch_has_unique_followers_and_exact_return_set() {
        let ids = ["b".to_owned(), "c".to_owned()];
        assert!(check_batch(Head::Exact("a"), &ids).is_ok());
        for head in [ANY_HEAD, Head::Empty, Head::Exact("b"), Head::Exact("")] {
            assert_eq!(
                check_batch(head, &ids).unwrap_err().field.as_deref(),
                Some("batch")
            );
        }
        assert!(check_batch(Head::Exact("a"), &["b".into(), "b".into()]).is_err());
        assert!(check_return_batch(&ids, None).is_err());
        assert!(check_return_batch(
            &ids,
            Some(&HashMap::from([("c".into(), Some(0)), ("b".into(), None)]))
        )
        .is_ok());
    }
    #[test]
    fn steering_is_only_replayed_after_terminal_state() {
        for outcome in ["steering", "steered"] {
            assert!(steer_replayed(AdmissionStatus::Terminal, Some(outcome)));
            assert!(!steer_replayed(AdmissionStatus::Started, Some(outcome)));
        }
        assert!(!steer_replayed(
            AdmissionStatus::Terminal,
            Some("completed")
        ));
        assert!("bad".parse::<AdmissionIntent>().is_err());
    }
}
