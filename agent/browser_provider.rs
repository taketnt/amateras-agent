//! Provider lifecycle signatures for an explicitly supplied host. No default implementation.
use super::provider_base::ProviderBase;
use std::collections::BTreeMap;

/// An opaque host reference stands in for a credential-bearing CDP URL.
pub struct SessionMetadata {
    pub session_name: String,
    pub bb_session_id: String,
    pub endpoint_handle: u64,
    pub expires_at: Option<String>,
    pub features: BTreeMap<String, bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionError {
    NotConfigured,
    PermissionDenied,
    Unavailable,
}

pub trait BrowserProvider: ProviderBase {
    /// Must consult local metadata only and never start a session.
    fn is_available(&self) -> bool;
    fn create_session(&self, task_id: &str) -> Result<SessionMetadata, SessionError>;
    fn close_session(&self, session_id: &str) -> bool;
    fn emergency_cleanup(&self, session_id: &str);
}
