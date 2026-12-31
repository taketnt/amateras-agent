//! Pure OAuth state evaluation. No access to grant material or network.
use serde_json::{json, Value};

pub const WATCHED_OAUTH_PROVIDERS: &[&str] = &["openai-codex", "anthropic"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthHealthStatus {
    Healthy,
    Stale,
    Absent,
}

impl AuthHealthStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Stale => "stale",
            Self::Absent => "absent",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StaleReason {
    RefreshRejected,
    ExpiredNoRefresh,
    ApiRejected401,
    MissingTokens,
    ProbeUnreachable,
}

impl StaleReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RefreshRejected => "refresh_rejected",
            Self::ExpiredNoRefresh => "expired_no_refresh",
            Self::ApiRejected401 => "api_rejected_401",
            Self::MissingTokens => "missing_tokens",
            Self::ProbeUnreachable => "probe_unreachable",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::RefreshRejected => "Refresh rejected. Sign in again.",
            Self::ExpiredNoRefresh => "The expired grant could not be refreshed.",
            Self::ApiRejected401 => "The provider rejected OAuth authentication. Sign in again.",
            Self::MissingTokens => "No usable OAuth grant. Sign in again.",
            Self::ProbeUnreachable => "Verification unavailable. Retry manually.",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProviderAuthHealth {
    pub provider: String,
    pub profile: Option<String>,
    pub status: AuthHealthStatus,
    pub reason: Option<StaleReason>,
    pub checked_at: f64,
}

impl ProviderAuthHealth {
    pub fn to_payload(&self) -> Value {
        let label = match self.provider.as_str() {
            "openai-codex" => "OpenAI Codex",
            "anthropic" => "Anthropic",
            _ => "Unknown",
        };
        let mut v = json!({"provider":self.provider,"provider_label":label,"status":self.status.as_str(),
            "checked_at":self.checked_at,"cli_command":format!("amateras auth add {}",self.provider)});
        if let Some(r) = self.reason {
            v["reason"] = json!(r.as_str());
            v["detail"] = json!(r.detail());
        }
        if let Some(name) = &self.profile {
            v["profile"] = json!(name);
        }
        v
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grant {
    Absent,
    Healthy,
    NeedsRefresh,
    Terminal,
    Transient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verification {
    Accepted,
    Rejected,
    RefreshRejected,
    Missing,
    Unreachable,
}

impl Verification {
    pub fn from_http(status: u16) -> Self {
        match status {
            200..=299 => Self::Accepted,
            401 | 403 => Self::Rejected,
            _ => Self::Unreachable,
        }
    }
}

/// Verification is a completed user-authorized observation, never a trigger.
pub fn evaluate_provider_auth_health(
    provider: &str,
    profile: &str,
    grant: Grant,
    verification: Option<Verification>,
    now: f64,
) -> ProviderAuthHealth {
    use AuthHealthStatus::*;
    use StaleReason::*;
    let provider = provider.trim().to_ascii_lowercase();
    let (status, reason) =
        if !WATCHED_OAUTH_PROVIDERS.contains(&provider.as_str()) || grant == Grant::Absent {
            (Absent, None)
        } else {
            match verification {
                Some(Verification::Accepted) => (Healthy, None),
                Some(Verification::Rejected) => (Stale, Some(ApiRejected401)),
                Some(Verification::RefreshRejected) => (Stale, Some(RefreshRejected)),
                Some(Verification::Missing) => (Stale, Some(MissingTokens)),
                Some(Verification::Unreachable) => (Stale, Some(ProbeUnreachable)),
                None => match grant {
                    Grant::Healthy => (Healthy, None),
                    Grant::Terminal => (Stale, Some(RefreshRejected)),
                    Grant::Transient => (Stale, Some(ProbeUnreachable)),
                    Grant::NeedsRefresh => (Stale, Some(ExpiredNoRefresh)),
                    Grant::Absent => (Absent, None),
                },
            }
        };
    let name = profile.trim();
    ProviderAuthHealth {
        provider,
        status,
        reason,
        checked_at: now,
        profile: (!name.is_empty() && name != "default").then(|| name.to_owned()),
    }
}

crate::native::records::labels! {
    AuthHealthStatus {
        Healthy => "healthy",
        Stale => "stale",
        Absent => "absent",
    }
}

crate::native::records::labels! {
    StaleReason {
        RefreshRejected => "refresh_rejected",
        ExpiredNoRefresh => "expired_no_refresh",
        ApiRejected401 => "api_rejected_401",
        MissingTokens => "missing_tokens",
        ProbeUnreachable => "probe_unreachable",
    }
}

crate::native::failure::named! {
    TransientAuthEvalError: ["RuntimeError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejection_and_transport_errors_are_distinct() {
        let check = |code| {
            evaluate_provider_auth_health(
                "anthropic",
                "default",
                Grant::Healthy,
                Some(Verification::from_http(code)),
                1.0,
            )
            .to_payload()
        };
        assert_eq!(check(403)["reason"], "api_rejected_401");
        assert_eq!(check(429)["reason"], "probe_unreachable");
        assert!(check(204).get("profile").is_none());
        assert_eq!(check(204)["status"], "healthy");
    }
}
