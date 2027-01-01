//! Session runtime authority.
use super::admissions::Object;
use crate::persistence::core::{
    errors::PersistenceError,
    identity::{JsonValue, SessionId},
};
use std::collections::HashSet;
macro_rules! labels {
 ($name:ident {$($variant:ident=>$label:literal),+})=>{
 #[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
 pub enum $name{$($variant),+}
 impl $name {pub const fn as_str(self)->&'static str { match self { $(Self::$variant=>$label),+ } }}
 impl std::str::FromStr for $name {type Err=&'static str; fn from_str(s:&str)->Result<Self,Self::Err>{match s{$($label=>Ok(Self::$variant),)+_=>Err(concat!("invalid ",stringify!($name)))}}}
 };
}
use super::{
    admissions::GateRefusal,
    vocabulary::{admission_fingerprint, OwnerRule},
};
use crate::persistence::core::errors::AuthorityRefusal;
use serde_json::json;
labels!(PickOperation{Model=>"model",Reasoning=>"reasoning"});
labels!(ProjectMembershipState{Assigned=>"assigned",Detached=>"detached",Auto=>"auto"});
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryWrite {
    ClaimHistory(ClaimHistory),
    ImportControl(ImportControl),
}
#[derive(Clone, Debug, PartialEq)]
pub enum GenerationChain {
    ApiGenerations(ApiGenerations),
    RoomGenerations(RoomGenerations),
    LocalGenerations(LocalGenerations),
}
#[derive(Clone, Debug, PartialEq)]
pub enum MutationPreparation {
    LocalSnapshot(LocalSnapshot),
    MutationOutcome(MutationOutcome),
}
#[derive(Clone, Debug, PartialEq)]
pub enum ChatPickPreparation {
    Replay(Object),
    State(SessionRuntimeState),
}
pub const COMPACTED_TARGET_DETAIL: &str =
    "compacted: target user message was summarized when the session was compressed";
#[derive(Clone, Debug, PartialEq)]
pub struct ChatPickParams {
    pub request_id: String,
    pub operation: String,
    pub payload: Object,
    pub expected_revision: i64,
    pub expected_generation: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ModelPick {
    pub model: String,
    pub provider: Option<String>,
    pub confirm: Option<String>,
    pub reasoning: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    pub title: Option<String>,
    pub through_message_id: Option<i64>,
    pub mcp_servers_fingerprint: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ReasoningPick {
    pub effort: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub cwd: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct EditorMcp {
    pub fingerprint: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct EditPolicy {
    pub policy: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Compress {
    pub focus: Option<String>,
    pub preview: Option<bool>,
    pub partial: Option<bool>,
    pub keep_last: Option<i64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Delete {
    pub keep_pinned: Option<bool>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Reset {}
#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    pub sessions: Vec<JsonValue>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Rewind {
    pub target_message_id: i64,
    pub preserve_compaction_handoff: Option<bool>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Rename {
    pub title: String,
    pub voice_chat: Option<bool>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Archive {
    pub archived: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectMembership {
    state: ProjectMembershipState,
    project_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Sidebar {
    pub title: Option<String>,
    pub archived: Option<bool>,
    pub hidden: Option<bool>,
    pub pinned: Option<bool>,
    pub unread: Option<bool>,
    pub project_membership: Option<ProjectMembership>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRuntimeState {
    pub revision: i64,
    pub generation: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct LocalSnapshot {
    pub receipt: Object,
    pub target: String,
    pub target_revision: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedMutation {
    pub snapshot: LocalSnapshot,
    pub values: Object,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SessionGone {
    pub session_ids: Vec<String>,
    pub reason: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct MutationOutcome {
    pub result: Object,
    pub replayed: bool,
    pub gone: Option<SessionGone>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryActor {
    pub profile_id: String,
    pub subject: String,
    pub login_label: Option<String>,
    pub may_create: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ClaimHistory {
    pub actor: HistoryActor,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ImportControl {
    pub actor: HistoryActor,
    pub session_ids: Vec<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DeferredPick {
    pub operation: PickOperation,
    pub principal_id: String,
    pub request_id: String,
    pub payload: Object,
    pub shown: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct StoredDeferredPick {
    pub pick: Object,
    pub stored: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PinnedIdentity {
    pub principal_id: String,
    pub request_id: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ApiGenerations {
    pub session_id: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RoomGenerations {
    pub identity: [String; 4],
}
#[derive(Clone, Debug, PartialEq)]
pub struct LocalGenerations {
    pub profile_id: String,
    pub principal_id: String,
    pub base_request_id: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct GenerationRow {
    pub title: Option<String>,
    pub source: Option<String>,
    pub archived: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct GenerationPick {
    pub generation: i64,
    pub session_id: String,
    pub row: Option<GenerationRow>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DeleteFootprint {
    pub targets: Vec<SessionId>,
    pub children: Vec<SessionId>,
}
pub trait SessionRuntimeRepository: Send + Sync {
    fn begin_epoch(&self, instance_id: &str) -> Result<i64, PersistenceError>;
    #[allow(clippy::too_many_arguments)]
    fn prepare_mutation(
        &self,
        epoch: i64,
        principal_id: &str,
        session_id: &str,
        request_id: &str,
        expected_revision: i64,
        command: &MutationCommand,
        expected_generation: Option<i64>,
        live_guard: Option<&GateRefusal>,
    ) -> Result<MutationPreparation, PersistenceError>;
    #[allow(clippy::too_many_arguments)]
    fn mutate(
        &self,
        epoch: i64,
        principal_id: &str,
        session_id: &str,
        request_id: &str,
        expected_revision: i64,
        command: &MutationCommand,
        expected_generation: Option<i64>,
        live_guard: Option<&GateRefusal>,
        history: Option<&HistoryWrite>,
        prepared: Option<&PreparedMutation>,
        media_root: Option<&str>,
        owner: Option<&OwnerRule>,
    ) -> Result<MutationOutcome, PersistenceError>;
    fn defer_model_pick(
        &self,
        epoch: i64,
        key: &str,
        digest: &str,
        session_id: &str,
        pick: &DeferredPick,
    ) -> Result<Object, PersistenceError>;
    fn forget_deferred_pick(&self, session_id: &str, stored: &str) -> Result<(), PersistenceError>;
    fn mark_deferred_pick_asked(
        &self,
        session_id: &str,
        stored: &str,
        confirm: &str,
    ) -> Result<(), PersistenceError>;
    fn replace_deferred_pick(
        &self,
        session_id: &str,
        stored: &str,
        pick: &Object,
    ) -> Result<String, PersistenceError>;
    fn commit_chat_pick(
        &self,
        epoch: i64,
        key: &str,
        digest: &str,
        session_id: &str,
        params: &ChatPickParams,
        result: &Object,
    ) -> Result<Object, PersistenceError>;
    fn commit_refreshed_policy(
        &self,
        epoch: i64,
        session_id: &str,
        old: &Object,
        new: &Object,
        generation: i64,
    ) -> Result<i64, PersistenceError>;
    fn store_viewer_close(
        &self,
        epoch: i64,
        session_id: &str,
        record: &str,
    ) -> Result<(), PersistenceError>;
    fn forget_viewer_close(
        &self,
        epoch: i64,
        session_id: &str,
        record: &str,
    ) -> Result<bool, PersistenceError>;
    fn forget_finished_viewer_closes(&self, epoch: i64) -> Result<i64, PersistenceError>;
    fn end_unless_ledger_busy(
        &self,
        session_id: &str,
        session_key: Option<&str>,
        end_reason: &str,
    ) -> Result<bool, PersistenceError>;
    fn end_after_settlement(
        &self,
        epoch: i64,
        session_id: &str,
        admission_id: &str,
        generation: i64,
        admission_epoch: i64,
        reason: &str,
    ) -> Result<bool, PersistenceError>;
    fn current_epoch(&self) -> Result<Option<i64>, PersistenceError>;
    fn has_mutation_receipt(
        &self,
        principal_id: &str,
        session_id: &str,
        request_id: &str,
    ) -> Result<bool, PersistenceError>;
    fn deferred_pick(
        &self,
        session_id: &str,
    ) -> Result<Option<StoredDeferredPick>, PersistenceError>;
    fn prepare_chat_pick(
        &self,
        epoch: i64,
        key: &str,
        digest: &str,
        session_id: &str,
        params: &ChatPickParams,
    ) -> Result<ChatPickPreparation, PersistenceError>;
    fn policy_picks(&self, session_id: &str) -> Result<HashSet<String>, PersistenceError>;
    fn retired_session(&self, session_id: &str) -> Result<bool, PersistenceError>;
    fn first_generation(
        &self,
        chain: &GenerationChain,
        pinned: Option<&PinnedIdentity>,
        start: i64,
    ) -> Result<GenerationPick, PersistenceError>;
    fn expiring_retirements(
        &self,
        session_ids: &[String],
    ) -> Result<HashSet<String>, PersistenceError>;
    fn viewer_close(&self, session_id: &str) -> Result<Option<String>, PersistenceError>;
    fn viewer_closes(&self) -> Result<Vec<(String, String)>, PersistenceError>;
    fn pending_ledger_status(&self, session_key: &str) -> Result<Option<String>, PersistenceError>;
    fn delete_footprint(
        &self,
        session_id: &SessionId,
        owner: Option<&OwnerRule>,
    ) -> Result<DeleteFootprint, PersistenceError>;
}
#[derive(Clone, Debug, PartialEq)]
pub enum MutationCommand {
    ModelPick(ModelPick),
    Branch(Branch),
    ReasoningPick(ReasoningPick),
    Workspace(Workspace),
    EditorMcp(EditorMcp),
    EditPolicy(EditPolicy),
    Compress(Compress),
    Delete(Delete),
    Reset(Reset),
    Import(Import),
    Rewind(Rewind),
    Rename(Rename),
    Archive(Archive),
    Sidebar(Sidebar),
}
impl MutationCommand {
    pub fn changes_policy(&self) -> bool {
        matches!(
            self,
            Self::ModelPick(_)
                | Self::ReasoningPick(_)
                | Self::Workspace(_)
                | Self::EditorMcp(_)
                | Self::EditPolicy(_)
        )
    }
    pub fn operation(&self) -> &'static str {
        match self {
            Self::ModelPick(_) => "model",
            Self::Branch(_) => "branch",
            Self::ReasoningPick(_) => "reasoning",
            Self::Workspace(_) => "workspace",
            Self::EditorMcp(_) => "editor_mcp",
            Self::EditPolicy(_) => "edit_policy",
            Self::Compress(_) => "compress",
            Self::Delete(_) => "delete",
            Self::Reset(_) => "reset",
            Self::Import(_) => "import",
            Self::Rewind(_) => "rewind",
            Self::Rename(_) => "rename",
            Self::Archive(_) => "archive",
            Self::Sidebar(_) => "sidebar",
        }
    }
    pub fn payload(&self) -> Object {
        let mut out = Object::new();
        match self {
            Self::ModelPick(v) => {
                out.insert("model".into(), json!(v.model));
                if let Some(x) = &v.provider {
                    out.insert("provider".into(), json!(x));
                }
                if let Some(x) = &v.confirm {
                    out.insert("confirm".into(), json!(x));
                }
                if let Some(x) = &v.reasoning {
                    out.insert("reasoning".into(), json!(x));
                }
            }
            Self::Branch(v) => {
                if let Some(x) = &v.title {
                    out.insert("title".into(), json!(x));
                }
                if let Some(x) = &v.through_message_id {
                    out.insert("through_message_id".into(), json!(x));
                }
                if let Some(fp) = &v.mcp_servers_fingerprint {
                    out.insert("mcp_servers".into(), json!({"fingerprint":fp}));
                }
            }
            Self::ReasoningPick(v) => {
                out.insert("effort".into(), json!(v.effort));
            }
            Self::Workspace(v) => {
                out.insert("cwd".into(), json!(v.cwd));
            }
            Self::EditorMcp(v) => {
                out.insert("mcp_servers".into(), json!({"fingerprint":v.fingerprint}));
            }
            Self::EditPolicy(v) => {
                out.insert("policy".into(), json!(v.policy));
            }
            Self::Compress(v) => {
                if let Some(x) = &v.focus {
                    out.insert("focus".into(), json!(x));
                }
                if let Some(x) = &v.preview {
                    out.insert("preview".into(), json!(x));
                }
                if let Some(x) = &v.partial {
                    out.insert("partial".into(), json!(x));
                }
                if let Some(x) = &v.keep_last {
                    out.insert("keep_last".into(), json!(x));
                }
            }
            Self::Delete(v) => {
                if let Some(x) = &v.keep_pinned {
                    out.insert("keep_pinned".into(), json!(x));
                }
            }
            Self::Reset(_) => {}
            Self::Import(v) => {
                out.insert("sessions".into(), json!(v.sessions));
            }
            Self::Rewind(v) => {
                out.insert("target_message_id".into(), json!(v.target_message_id));
                if let Some(x) = &v.preserve_compaction_handoff {
                    out.insert("preserve_compaction_handoff".into(), json!(x));
                }
            }
            Self::Rename(v) => {
                out.insert("title".into(), json!(v.title));
                if let Some(x) = &v.voice_chat {
                    out.insert("voice_chat".into(), json!(x));
                }
            }
            Self::Archive(v) => {
                out.insert("archived".into(), json!(v.archived));
            }
            Self::Sidebar(v) => {
                if let Some(x) = &v.title {
                    out.insert("title".into(), json!(x));
                }
                if let Some(x) = &v.archived {
                    out.insert("archived".into(), json!(x));
                }
                if let Some(x) = &v.hidden {
                    out.insert("hidden".into(), json!(x));
                }
                if let Some(x) = &v.pinned {
                    out.insert("pinned".into(), json!(x));
                }
                if let Some(x) = &v.unread {
                    out.insert("unread".into(), json!(x));
                }
                if let Some(p) = &v.project_membership {
                    out.insert("project_membership".into(), p.to_wire());
                }
            }
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetadataType {
    Text,
    Boolean,
}
pub const METADATA_FIELDS: &[(&str, MetadataType)] = &[
    ("title", MetadataType::Text),
    ("archived", MetadataType::Boolean),
    ("hidden", MetadataType::Boolean),
    ("pinned", MetadataType::Boolean),
    ("unread", MetadataType::Boolean),
];

fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::new("invalid_params")
}

pub fn mutation_receipt_key(
    principal_id: &str,
    session_id: &str,
    request_id: &str,
    operation: &str,
    payload: &Object,
    expected_revision: Option<i64>,
    expected_generation: Option<i64>,
) -> (String, String) {
    let identity = admission_fingerprint(
        session_id,
        &json!({"principal":principal_id,"request":request_id}),
    );
    let mut fp =
        json!({"operation":operation,"payload":payload,"expected_revision":expected_revision});
    if let Some(generation) = expected_generation {
        fp["expected_generation"] = json!(generation);
    }
    (
        format!("gateway.mutation.v1.{identity}"),
        admission_fingerprint(session_id, &fp),
    )
}

pub fn chat_pick_key(
    principal_id: &str,
    session_id: &str,
    params: &ChatPickParams,
) -> Result<(String, String), AuthorityRefusal> {
    if [principal_id, session_id, &params.request_id]
        .iter()
        .any(|v| v.is_empty() || v.chars().count() > 1024)
        || params.expected_revision < 0
        || params.expected_generation < 0
    {
        return Err(invalid());
    }
    Ok(mutation_receipt_key(
        principal_id,
        session_id,
        &params.request_id,
        &params.operation,
        &params.payload,
        Some(params.expected_revision),
        Some(params.expected_generation),
    ))
}

impl ProjectMembership {
    pub fn new(
        state: ProjectMembershipState,
        project_id: Option<String>,
    ) -> Result<Self, AuthorityRefusal> {
        match (state, project_id.as_deref()) {
            (ProjectMembershipState::Assigned, Some(id))
                if !id.trim().is_empty() && id.chars().count() <= 256 => {}
            (ProjectMembershipState::Detached | ProjectMembershipState::Auto, None) => (),
            _ => return Err(invalid()),
        }
        Ok(Self { state, project_id })
    }

    pub fn state(&self) -> ProjectMembershipState {
        self.state
    }
    pub fn project_id(&self) -> Option<&str> {
        self.project_id.as_deref()
    }
    pub fn to_wire(&self) -> JsonValue {
        let mut v = json!({"state":self.state.as_str()});
        if let Some(id) = &self.project_id {
            v["project_id"] = json!(id);
        }
        v
    }
    pub fn stored_value(&self) -> Option<&str> {
        match self.state {
            ProjectMembershipState::Assigned => self.project_id(),
            ProjectMembershipState::Detached => Some(""),
            ProjectMembershipState::Auto => None,
        }
    }
}

pub fn parse_project_membership(value: &JsonValue) -> Result<ProjectMembership, AuthorityRefusal> {
    let state = value["state"]
        .as_str()
        .ok_or_else(invalid)?
        .parse()
        .map_err(|_| invalid())?;
    let membership =
        ProjectMembership::new(state, value["project_id"].as_str().map(str::to_owned))?;
    if &membership.to_wire() != value {
        return Err(invalid());
    }
    Ok(membership)
}

impl MutationCommand {
    pub fn requires_generation(&self) -> bool {
        matches!(
            self,
            Self::Delete(_)
                | Self::Rewind(_)
                | Self::Reset(_)
                | Self::Branch(_)
                | Self::ModelPick(_)
                | Self::Compress(_)
        )
    }
}

fn reasoning_level(s: &str) -> bool {
    matches!(
        s.trim().to_lowercase().as_str(),
        "minimal"
            | "low"
            | "medium"
            | "high"
            | "xhigh"
            | "max"
            | "ultra"
            | "persistent"
            | "none"
            | "false"
            | "disabled"
    )
}

/// Re-encode each typed command and require an exact match. This rejects extra
/// keys, explicit nulls in optional fields, and mistyped optional scalars.
pub fn parse_mutation(
    operation: &str,
    payload: &JsonValue,
) -> Result<MutationCommand, AuthorityRefusal> {
    let object = payload.as_object().ok_or_else(invalid)?;
    let text = |k: &str| payload[k].as_str().map(str::to_owned);
    let flag = |k: &str| payload[k].as_bool();
    let positive = |k: &str| payload[k].as_i64().filter(|n| *n > 0);
    let fingerprint = || {
        payload["mcp_servers"]["fingerprint"]
            .as_str()
            .map(str::to_owned)
    };
    let command = match operation {
        "model"
            if object
                .values()
                .all(|x| x.as_str().is_some_and(|v| !v.trim().is_empty()))
                && payload["reasoning"].as_str().is_none_or(reasoning_level) =>
        {
            MutationCommand::ModelPick(ModelPick {
                model: text("model").ok_or_else(invalid)?,
                provider: text("provider"),
                confirm: text("confirm"),
                reasoning: text("reasoning"),
            })
        }
        "branch" => MutationCommand::Branch(Branch {
            title: text("title"),
            through_message_id: positive("through_message_id"),
            mcp_servers_fingerprint: fingerprint(),
        }),
        "reasoning" if payload["effort"].as_str().is_none_or(reasoning_level) => {
            MutationCommand::ReasoningPick(ReasoningPick {
                effort: text("effort"),
            })
        }
        "workspace" => MutationCommand::Workspace(Workspace {
            cwd: text("cwd")
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(invalid)?,
        }),
        "editor_mcp" => MutationCommand::EditorMcp(EditorMcp {
            fingerprint: fingerprint().ok_or_else(invalid)?,
        }),
        "edit_policy" => MutationCommand::EditPolicy(EditPolicy {
            policy: text("policy")
                .filter(|s| matches!(s.as_str(), "ask" | "workspace_session" | "session"))
                .ok_or_else(invalid)?,
        }),
        "compress" if !object.contains_key("keep_last") || flag("partial") == Some(true) => {
            MutationCommand::Compress(Compress {
                focus: text("focus"),
                preview: flag("preview"),
                partial: flag("partial"),
                keep_last: positive("keep_last"),
            })
        }
        "reset" => MutationCommand::Reset(Reset {}),
        "delete" => MutationCommand::Delete(Delete {
            keep_pinned: flag("keep_pinned"),
        }),
        "import" => MutationCommand::Import(Import {
            sessions: payload["sessions"].as_array().ok_or_else(invalid)?.clone(),
        }),
        "rewind" => MutationCommand::Rewind(Rewind {
            target_message_id: positive("target_message_id").ok_or_else(invalid)?,
            preserve_compaction_handoff: flag("preserve_compaction_handoff"),
        }),
        "rename" => {
            let title = text("title").ok_or_else(invalid)?;
            let voice_chat = flag("voice_chat");
            if object.contains_key("voice_chat")
                && (voice_chat != Some(true) || title.trim().is_empty())
            {
                return Err(invalid());
            }
            MutationCommand::Rename(Rename { title, voice_chat })
        }
        "archive" => MutationCommand::Archive(Archive {
            archived: flag("archived").ok_or_else(invalid)?,
        }),
        "sidebar" if !object.is_empty() => MutationCommand::Sidebar(Sidebar {
            title: text("title"),
            archived: flag("archived"),
            hidden: flag("hidden"),
            pinned: flag("pinned"),
            unread: flag("unread"),
            project_membership: object
                .get("project_membership")
                .map(parse_project_membership)
                .transpose()?,
        }),
        _ => return Err(invalid()),
    };
    if &command.payload() != object {
        return Err(invalid());
    }
    Ok(command)
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ChatPickParams {
        request_id,
        operation,
        payload,
        expected_revision,
        expected_generation,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionRuntimeState {
        revision,
        generation,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    LocalSnapshot {
        receipt,
        target,
        target_revision,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionGone {
        session_ids,
        reason,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    HistoryActor {
        profile_id,
        subject,
        login_label,
        may_create,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    StoredDeferredPick {
        pick,
        stored,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PinnedIdentity {
        principal_id,
        request_id,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ApiGenerations {
        session_id,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    LocalGenerations {
        profile_id,
        principal_id,
        base_request_id,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    GenerationRow {
        title,
        source,
        archived,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    DeleteFootprint {
        targets [many SessionId],
        children [many SessionId],
    }
}

/// Return the policy only while this generation still owns the live projection.
#[derive(Clone, Copy)]
pub struct PickScope<'a> {
    pub epoch: i64,
    pub profile: &'a str,
    pub principal: &'a str,
    pub sid: &'a str,
}
pub struct PickState {
    pub revision: i64,
    pub generation: i64,
    pub policy: JsonValue,
    pub pending: Option<StoredDeferredPick>,
}
pub trait DeferredRuntime: PolicyRuntime {
    fn pick_state(&self, scope: PickScope<'_>) -> Result<PickState, PersistenceError>;
    fn queue_busy(
        &self,
        scope: PickScope<'_>,
        revision: i64,
        generation: i64,
        pick: &DeferredPick,
    ) -> Result<Object, PersistenceError>;
    fn settle_pick(
        &self,
        scope: PickScope<'_>,
        state: &PickState,
        remainder: Option<&Object>,
    ) -> Result<(), PersistenceError>;
}

pub trait RefreshRuntime: DeferredRuntime {
    fn assert_refresh_epoch(&self, epoch: i64) -> Result<(), PersistenceError>;
    fn commit_refresh_scoped(
        &self,
        scope: PickScope<'_>,
        state: &PickState,
        new: &Object,
    ) -> Result<i64, PersistenceError>;
}
pub trait PolicyRuntime: SessionRuntimeRepository {
    fn current_policy(
        &self,
        epoch: i64,
        profile: &str,
        principal: &str,
        sid: &str,
        generation: i64,
    ) -> Result<Option<JsonValue>, PersistenceError>;
}

/// Read the current target under the same authority as the pending mutation.
/// The transcript token is private to preparation and commit.
pub trait CompressionRuntime: SessionRuntimeRepository {
    fn compression_input(
        &self,
        epoch: i64,
        profile: &str,
        principal: &str,
        sid: &str,
        snapshot: &JsonValue,
    ) -> Result<(Vec<JsonValue>, String), PersistenceError>;
    fn compression_current(
        &self,
        epoch: i64,
        profile: &str,
        principal: &str,
        sid: &str,
        target: &str,
        generation: i64,
    ) -> Result<bool, PersistenceError>;
}

/// A consistent view of the active binding and its logical execution fence.
pub trait ResetRuntime: SessionRuntimeRepository {
    fn reset_binding(
        &self,
        epoch: i64,
        profile: &str,
        principal: &str,
        sid: &str,
    ) -> Result<(i64, super::bindings::SessionBinding), PersistenceError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_mutations_retain_wire_shape() {
        for (op, v) in [
            ("model", json!({"model":"m","reasoning":" High "})),
            (
                "branch",
                json!({"through_message_id":1,"mcp_servers":{"fingerprint":"fp"}}),
            ),
            ("reasoning", json!({"effort":null})),
            ("workspace", json!({"cwd":"/tmp"})),
            ("editor_mcp", json!({"mcp_servers":{"fingerprint":""}})),
            ("edit_policy", json!({"policy":"ask"})),
            ("compress", json!({"partial":true,"keep_last":1})),
            ("delete", json!({"keep_pinned":false})),
            ("reset", json!({})),
            ("import", json!({"sessions":[{"id":"s"}]})),
            ("rewind", json!({"target_message_id":42})),
            ("rename", json!({"title":"voice","voice_chat":true})),
            ("archive", json!({"archived":true})),
            (
                "sidebar",
                json!({"hidden":false,"project_membership":{"state":"assigned","project_id":"x"}}),
            ),
        ] {
            let parsed = parse_mutation(op, &v).unwrap();
            assert_eq!(parsed.operation(), op);
            assert_eq!(JsonValue::Object(parsed.payload()), v);
        }
    }
    #[test]
    fn invalid_mutations_never_silently_drop_fields() {
        for (op, v) in [
            ("model", json!({"model":" "})),
            (
                "branch",
                json!({"mcp_servers":{"fingerprint":"x","extra":true}}),
            ),
            ("compress", json!({"keep_last":1})),
            ("compress", json!({"partial":true,"keep_last":true})),
            ("rename", json!({"voice_chat":true,"title":" "})),
            ("reset", json!({"extra":0})),
            ("delete", json!({"keep_pinned":null})),
            ("reasoning", json!({"effort":"unknown"})),
            ("sidebar", json!({"hidden":1})),
            ("sidebar", json!({})),
            ("rewind", json!({"target_message_id":0})),
        ] {
            assert_eq!(parse_mutation(op, &v).unwrap_err().reason, "invalid_params");
        }
    }
    #[test]
    fn explicit_detach_differs_from_automatic_membership() {
        for (state, id) in [("auto", None), ("detached", Some(""))] {
            assert_eq!(
                parse_project_membership(&json!({"state":state}))
                    .unwrap()
                    .stored_value(),
                id
            );
            assert!(parse_project_membership(&json!({"state":state,"project_id":null})).is_err());
        }
    }
    #[test]
    fn retry_key_is_stable_but_fingerprint_includes_fences() {
        let mut params = ChatPickParams {
            request_id: "r".into(),
            operation: "model".into(),
            payload: Object::new(),
            expected_revision: 1,
            expected_generation: 0,
        };
        let (key, fp) = chat_pick_key("p", "s", &params).unwrap();
        params.expected_generation = 1;
        let (again, changed) = chat_pick_key("p", "s", &params).unwrap();
        assert_eq!(key, again);
        assert_ne!(fp, changed);
        params.expected_revision = -1;
        assert!(chat_pick_key("p", "s", &params).is_err());
    }
}
