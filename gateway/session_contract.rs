//! Authenticated session API. Live execution state stays in the authority.
pub use crate::persistence::core::errors::AuthorityRefusal;
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub type SessionResult<T> = Result<T, AuthorityRefusal>;
pub type JsonObject = serde_json::Map<String, Value>;
pub const CANONICAL_GATEWAY_PROTOCOL: &str = "hermes-gateway-v1";
pub fn subscription_required() -> Value {
    json!({"field":"subscription","detail":"resume required"})
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionState {
    Idle,
    Running,
    Waiting,
    Unknown,
    Terminal,
}
impl ExecutionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Unknown => "unknown",
            Self::Terminal => "terminal",
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct SessionActor {
    pub subject: String,
    pub profile_id: String,
    pub capabilities: BTreeSet<String>,
    pub transport_id: String,
}
impl SessionActor {
    pub fn require(&self, target: &SessionRef, capability: &str) -> SessionResult<()> {
        if self.profile_id.is_empty() || self.profile_id != target.profile_id {
            return Err(AuthorityRefusal::new("profile_mismatch"));
        }
        if self.subject.is_empty()
            || self.transport_id.is_empty()
            || target.session_id.is_empty()
            || !self.capabilities.contains(capability)
        {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionRef {
    pub profile_id: String,
    pub session_id: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHandle {
    pub session_ref: SessionRef,
    pub instance_id: String,
    pub authority_epoch: u64,
    pub revision: u64,
    pub execution_generation: u64,
    pub execution_state: ExecutionState,
}
#[derive(Clone)]
pub struct SessionCreate {
    pub request_id: String,
    pub cwd: String,
    pub source: String,
    pub policy: JsonObject,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Queue,
    Steer,
    Redirect,
}
#[derive(Clone)]
pub struct Submission {
    pub request_id: String,
    pub session_ref: SessionRef,
    pub payload: JsonObject,
    pub intent: Intent,
    pub interrupt_admission_id: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionStatus {
    Queued,
    Started,
    Unknown,
    Terminal,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmissionReceipt {
    pub admission_id: String,
    pub session_ref: SessionRef,
    pub sequence: u64,
    pub status: AdmissionStatus,
    pub outcome: Option<String>,
    pub authority_epoch: u64,
    pub execution_generation: Option<u64>,
}
#[derive(Clone, Copy)]
pub struct DetachedHoldWindow {
    pub first_detected_at: f64,
    pub check_deadline_at: f64,
    pub remaining_s: f64,
}
#[derive(Clone)]
pub struct PendingAdmission {
    pub receipt: AdmissionReceipt,
    pub input_id: String,
    pub text: String,
    pub controls: Vec<String>,
    pub steering: bool,
    pub client: Option<JsonObject>,
    pub automation: bool,
    pub display_kind: Option<String>,
    pub detached_hold: Option<DetachedHoldWindow>,
}
#[derive(Clone)]
pub struct SubscriptionSnapshot {
    pub subscription_id: String,
    pub handle: SessionHandle,
    pub replay_epoch: String,
    pub last_sequence: u64,
    pub history: Vec<JsonObject>,
    pub pending: Vec<PendingAdmission>,
    pub prompts: Vec<JsonObject>,
    pub transcript_target: Option<String>,
    pub turn_started_at: Option<f64>,
}
#[allow(async_fn_in_trait)]
pub trait SessionAuthority {
    async fn create(
        &self,
        actor: &SessionActor,
        request: SessionCreate,
    ) -> SessionResult<SessionHandle>;
    async fn resolve(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
    ) -> SessionResult<SessionHandle>;
    async fn attach(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        history: bool,
        replay_from: Option<(&str, u64)>,
    ) -> SessionResult<SubscriptionSnapshot>;
    async fn detach(
        &self,
        actor: &SessionActor,
        subscription_id: &str,
        end_reason: Option<&str>,
        reset_to: Option<&str>,
    ) -> SessionResult<()>;
    async fn submit(
        &self,
        actor: &SessionActor,
        request: Submission,
    ) -> SessionResult<AdmissionReceipt>;
    async fn receipt(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        id: &str,
    ) -> SessionResult<AdmissionReceipt>;
    async fn cancel_queued(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        id: &str,
    ) -> SessionResult<AdmissionReceipt>;
    async fn interrupt(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        generation: u64,
    ) -> SessionResult<SessionHandle>;
    async fn respond(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        generation: u64,
        prompt_id: &str,
        response: JsonObject,
    ) -> SessionResult<JsonObject>;
    async fn mutate(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        revision: u64,
        request_id: &str,
        action: &str,
        arguments: JsonObject,
    ) -> SessionResult<SessionHandle>;
}

#[test]
fn wire_states_and_actor_capabilities_are_profile_scoped() {
    use ExecutionState::*;
    assert_eq!(CANONICAL_GATEWAY_PROTOCOL, "hermes-gateway-v1");
    assert_eq!(
        subscription_required(),
        json!({"field":"subscription","detail":"resume required"})
    );
    assert_eq!(
        [Idle, Running, Waiting, Unknown, Terminal].map(ExecutionState::as_str),
        ["idle", "running", "waiting", "unknown", "terminal"]
    );
    let actor = SessionActor {
        subject: "owner".into(),
        profile_id: "p".into(),
        capabilities: BTreeSet::from(["session:read".into()]),
        transport_id: "local".into(),
    };
    let mut target = SessionRef {
        profile_id: "p".into(),
        session_id: "s".into(),
    };
    assert!(actor.require(&target, "session:read").is_ok());
    assert_eq!(
        actor.require(&target, "session:submit").unwrap_err().reason,
        "permission_denied"
    );
    target.profile_id = "q".into();
    assert_eq!(
        actor.require(&target, "session:read").unwrap_err().reason,
        "profile_mismatch"
    );
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionActor {
        subject,
        profile_id,
        capabilities,
        transport_id,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionRef {
        profile_id,
        session_id,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    DetachedHoldWindow {
        first_detected_at,
        check_deadline_at,
        remaining_s,
    }
}
