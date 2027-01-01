//! Durable subagent records.
use super::admissions::Object;
use crate::persistence::core::{
    errors::PersistenceError,
    identity::{DelegationId, JsonValue, SessionId},
};
macro_rules! labels {
 ($name:ident {$($variant:ident=>$label:literal),+})=>{
 #[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
 pub enum $name{$($variant),+}
 impl $name {pub const fn as_str(self)->&'static str { match self { $(Self::$variant=>$label),+ } }}
 impl std::str::FromStr for $name {type Err=&'static str; fn from_str(s:&str)->Result<Self,Self::Err>{match s{$($label=>Ok(Self::$variant),)+_=>Err(concat!("invalid ",stringify!($name)))}}}
 };
}
labels!(Dismissal{Dismissed=>"dismissed",Recorded=>"recorded"});
labels!(StopState{Stopped=>"stopped",Superseded=>"superseded"});
pub const AUTO_RESUME_MAX_ATTEMPTS: i64 = 2;
pub const SUBAGENT_EXPIRED_RETENTION_SECONDS: f64 = 604800.0;
pub const GATEWAY_SHUTDOWN: &str = "gateway_shutdown";
pub const AUTO_RESUME_CANCELLED: &str = "Not continued: its parent cancelled the automatic resume";
labels!(SubagentState{Running=>"running",Claimed=>"claimed",Resumable=>"resumable",Completed=>"completed",Stopped=>"stopped",Superseded=>"superseded",Expired=>"expired"});
#[derive(Clone, Debug, PartialEq)]
pub struct SubagentRecord {
    pub subagent_id: String,
    pub state: SubagentState,
    pub pinned: bool,
    pub stop_cause: Option<String>,
    pub owner_pid: Option<i64>,
    pub owner_started_at: Option<i64>,
    pub document: Object,
    pub created_at: f64,
    pub updated_at: f64,
    pub expires_at: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SubagentWrite {
    pub state: SubagentState,
    pub pinned: bool,
    pub stop_cause: Option<String>,
    pub owner_pid: Option<i64>,
    pub owner_started_at: Option<i64>,
    pub document: Object,
    pub expires_at: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SubagentLimits {
    pub ttl_hours: f64,
    pub max_resumable: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SubagentRecovery {
    pub subagent_id: String,
    pub owner_pid: Option<i64>,
    pub owner_started_at: Option<i64>,
    pub write: SubagentWrite,
}
#[derive(Clone, Debug, PartialEq)]
pub struct AutoResumeClaim {
    pub record: Option<SubagentRecord>,
    pub superseded: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct AutoStart {
    pub written: bool,
    pub cancelled: Option<String>,
}
labels!(AutoRefusal{Cancelled=>"cancelled",Transient=>"transient",Permanent=>"permanent"});
labels!(GiveUpOutcome{NotOwed=>"not_owed",NoRoute=>"no_route",RouteMoved=>"route_moved",Recorded=>"recorded"});
#[derive(Clone, Debug, PartialEq)]
pub struct DelegationRoute {
    pub delegation_id: DelegationId,
    pub origin_session: String,
    pub origin_ui_session_id: String,
    pub parent_session_id: Option<SessionId>,
    pub origin_session_id: String,
    pub task: Option<JsonValue>,
    pub result: Option<JsonValue>,
    pub dispatched_at: f64,
    pub updated_at: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct GaveUpCompletion {
    pub unit_updated_at: f64,
    pub event: Object,
    pub result: Object,
    pub owner_pid: i64,
    pub owner_started_at: Option<i64>,
}
pub trait SubagentLedger: Send + Sync {
    fn get_subagent(&self, subagent_id: &str) -> Result<Option<SubagentRecord>, PersistenceError>;
    fn list_inflight_subagents(&self) -> Result<Vec<SubagentRecord>, PersistenceError>;
    fn list_continuable_subagents(&self, unit_id: &str) -> Result<Vec<String>, PersistenceError>;
    fn list_pinned_subagents(
        &self,
        max_resumable: i64,
        now: Option<f64>,
    ) -> Result<Vec<SubagentRecord>, PersistenceError>;
    fn list_auto_resume_candidates(
        &self,
        owed_only: bool,
    ) -> Result<Vec<SubagentRecord>, PersistenceError>;
    fn has_owed_subagents(&self) -> Result<bool, PersistenceError>;
    fn list_waiting_subagents(
        &self,
        now: Option<f64>,
    ) -> Result<Vec<SubagentRecord>, PersistenceError>;
    fn subagent_parent_superseded(
        &self,
        parent_session_id: &SessionId,
    ) -> Result<Option<String>, PersistenceError>;
    fn get_delegation_route(
        &self,
        delegation_id: &DelegationId,
    ) -> Result<Option<DelegationRoute>, PersistenceError>;
    fn put_subagent(
        &self,
        subagent_id: &str,
        write: &SubagentWrite,
        expected: Option<&SubagentRecord>,
        limits: Option<&SubagentLimits>,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError>;
    fn start_auto_resumed_run(
        &self,
        subagent_id: &str,
        write: &SubagentWrite,
        expected: &SubagentRecord,
        owner_pid: i64,
        now: Option<f64>,
    ) -> Result<AutoStart, PersistenceError>;
    fn checkpoint_subagent(
        &self,
        subagent_id: &str,
        cwd: &str,
        repo_baselines: &Object,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError>;
    fn mark_subagents_gateway_shutdown(&self, owner_pid: i64) -> Result<i64, PersistenceError>;
    fn apply_subagent_limits(
        &self,
        limits: &SubagentLimits,
        subagent_id: Option<&str>,
        now: Option<f64>,
    ) -> Result<Option<SubagentRecord>, PersistenceError>;
    fn claim_subagent(
        &self,
        subagent_id: &str,
        expected_state: SubagentState,
        owner_pid: i64,
        owner_started_at: Option<i64>,
        expected_promised: Option<bool>,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError>;
    fn hand_back_subagent(
        &self,
        subagent_id: &str,
        state: SubagentState,
        promised: Option<bool>,
        owner_pid: Option<i64>,
    ) -> Result<(), PersistenceError>;
    #[allow(clippy::too_many_arguments)]
    fn note_subagent(
        &self,
        subagent_id: &str,
        note: &str,
        state: Option<SubagentState>,
        from_states: &[SubagentState],
        unpin: bool,
        unstarted_claim: bool,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError>;
    fn cancel_expired_subagent(
        &self,
        subagent_id: &str,
        note: &str,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError>;
    fn cancel_manual_subagent_claim(
        &self,
        subagent_id: &str,
        state: StopState,
        note: &str,
        now: Option<f64>,
    ) -> Result<bool, PersistenceError>;
    fn claim_auto_resume(
        &self,
        subagent_id: &str,
        expected_attempts: i64,
        parent_session_id: &SessionId,
        owner_pid: i64,
        owner_started_at: Option<i64>,
        now: Option<f64>,
    ) -> Result<AutoResumeClaim, PersistenceError>;
    fn confirm_auto_start(&self, subagent_id: &str) -> Result<Option<String>, PersistenceError>;
    fn settle_auto_refusal(
        &self,
        subagent_id: &str,
        claimed_at: f64,
        kind: AutoRefusal,
        attempts: i64,
        note: &str,
        owner_pid: i64,
    ) -> Result<(), PersistenceError>;
    fn give_up_auto_resume(
        &self,
        subagent_id: &str,
        reason: &str,
        unit_id: Option<&DelegationId>,
        completion: Option<&GaveUpCompletion>,
        now: Option<f64>,
    ) -> Result<GiveUpOutcome, PersistenceError>;
    fn supersede_subagents_for_session(
        &self,
        note: &str,
        session_key: &str,
        origin_ui_session_id: &str,
        parent_session_id: &str,
        promised_only: bool,
    ) -> Result<i64, PersistenceError>;
    fn dismiss_subagent(
        &self,
        expected: &SubagentRecord,
        note: &str,
        now: Option<f64>,
    ) -> Result<Option<Dismissal>, PersistenceError>;
}

impl SubagentRecord {
    /// A promised continuation is owed until a give-up is recorded, even if
    /// the record has already expired.
    pub fn owed(&self) -> bool {
        self.document.get("auto_promised").is_some_and(|v| match v {
            JsonValue::Null => false,
            JsonValue::Bool(b) => *b,
            JsonValue::Number(n) => n.as_f64() != Some(0.0),
            JsonValue::String(s) => !s.is_empty(),
            JsonValue::Array(a) => !a.is_empty(),
            JsonValue::Object(o) => !o.is_empty(),
        }) && self
            .document
            .get("auto_gave_up")
            .is_none_or(JsonValue::is_null)
    }
}

pub fn parent_superseded_note(tip_end_reason: Option<&str>, tip_exists: bool) -> Option<String> {
    use crate::persistence::conversation::sessions::is_automatic_end_reason;
    if !tip_exists {
        return Some("its parent session no longer exists".into());
    }
    let reason = tip_end_reason.filter(|s| !s.is_empty())?;
    (!is_automatic_end_reason(Some(reason))).then(|| format!("its parent session ended ({reason})"))
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SubagentLimits {
        ttl_hours,
        max_resumable,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    AutoStart {
        written,
        cancelled,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    DelegationRoute {
        delegation_id [one DelegationId],
        origin_session,
        origin_ui_session_id,
        parent_session_id [optional SessionId],
        origin_session_id,
        task,
        result,
        dispatched_at,
        updated_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    GaveUpCompletion {
        unit_updated_at,
        event,
        result,
        owner_pid,
        owner_started_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn sqlite_ledger_rejects_stale_writes_and_strips_claims() {
        use crate::persistence::sqlite::authority::subagents::SQLiteSubagentLedger;
        let ledger =
            SQLiteSubagentLedger::new(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        let mut write = SubagentWrite {
            state: SubagentState::Resumable,
            pinned: false,
            stop_cause: None,
            owner_pid: None,
            owner_started_at: None,
            expires_at: None,
            document: Object::new(),
        };
        write.document.insert("auto_promised".into(), json!(true));
        write.document.insert("auto_claim".into(), json!("unused"));
        assert!(ledger
            .put_subagent("a", &write, None, None, Some(1.))
            .unwrap());
        let first = ledger.get_subagent("a").unwrap().unwrap();
        assert!(first.owed());
        assert!(!first.document.contains_key("auto_claim"));
        write.pinned = true;
        assert!(ledger
            .put_subagent("a", &write, Some(&first), None, Some(2.))
            .unwrap());
        assert!(!ledger
            .put_subagent("a", &write, Some(&first), None, Some(3.))
            .unwrap());
        assert_eq!(ledger.get_subagent("a").unwrap().unwrap().updated_at, 2.);
    }
    #[test]
    fn promised_report_remains_owed_until_explicit_give_up() {
        let mut row = SubagentRecord {
            subagent_id: "a".into(),
            state: SubagentState::Expired,
            pinned: false,
            stop_cause: None,
            owner_pid: None,
            owner_started_at: None,
            document: Object::new(),
            created_at: 0.0,
            updated_at: 0.0,
            expires_at: Some(5.0),
        };
        assert!(!row.owed());
        row.document.insert("auto_promised".into(), json!(true));
        row.document.insert("auto_gave_up".into(), json!(null));
        assert!(row.owed());
        row.document.insert("auto_gave_up".into(), json!(false));
        assert!(!row.owed());
    }

    #[test]
    fn parent_survives_automatic_close_only() {
        assert_eq!(parent_superseded_note(Some("idle_timeout"), true), None);
        assert_eq!(parent_superseded_note(None, true), None);
        assert_eq!(
            parent_superseded_note(Some("closed"), true).unwrap(),
            "its parent session ended (closed)"
        );
        assert_eq!(
            parent_superseded_note(None, false).unwrap(),
            "its parent session no longer exists"
        );
        assert_eq!(
            "claimed".parse::<SubagentState>().unwrap().as_str(),
            "claimed"
        );
    }
}
