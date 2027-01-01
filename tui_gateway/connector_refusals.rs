//! Stable errors for the connection card protocol. Do not forward backend diagnostics.
use serde_json::Value;
pub type Reply = Result<Value, Failure>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Unmounted,
    NotOwner,
    Invalid,
    InvalidAnswer,
    Unavailable,
    UnknownOperation,
    UnknownTarget,
    ReissueRefused,
    LinkStillValid,
    Failed,
    InvalidResponse,
}
impl Failure {
    pub(super) fn reissue(reason: &str) -> Self {
        match reason {
            "unknown_target" => Self::UnknownTarget,
            "mixed_kinds" | "duplicate_target" => Self::Invalid,
            "link_still_valid" => Self::LinkStillValid,
            _ => Self::ReissueRefused,
        }
    }
    pub(super) fn public(self) -> (i32, &'static str) {
        match self {
            Self::Unmounted => (-32601, "unknown_method"),
            Self::NotOwner => (4001, "not_owner"),
            Self::Invalid => (4000, "invalid_params"),
            Self::InvalidAnswer => (4002, "invalid_answer"),
            Self::Unavailable => (4031, "connectors_unavailable"),
            Self::UnknownOperation => (4004, "unknown_operation"),
            Self::UnknownTarget => (4004, "unknown_target"),
            Self::ReissueRefused => (4002, "reissue_refused"),
            Self::LinkStillValid => (4002, "link_still_valid"),
            Self::Failed => (5034, "connector_request_failed"),
            Self::InvalidResponse => (5034, "invalid_connector_response"),
        }
    }
}
