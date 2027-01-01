//! Responses are typed proposals. An approval request never grants permission.
use serde_json::{Map, Value};
pub type Arguments = Map<String, Value>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailoverReason {
    Auth,
    AuthPermanent,
    Billing,
    RateLimit,
    UpstreamRateLimit,
    UpstreamBlocked,
    RegionBlocked,
    Overloaded,
    ServerError,
    Timeout,
    SslCertVerification,
    ContextOverflow,
    PayloadTooLarge,
    ImageTooLarge,
    ImageCorrupt,
    ModelNotFound,
    ProviderPolicyBlocked,
    DataPolicyDenied,
    ContentPolicyBlocked,
    GuardrailBlocked,
    ModelEntitlement,
    IncompleteResponse,
    FormatError,
    RoleAlternation,
    InvalidEncryptedContent,
    MultimodalToolContentUnsupported,
    ReasoningMandatory,
    ReasoningConfiguration,
    ThinkingSignature,
    LongContextTier,
    OauthLongContextBetaForbidden,
    LlamaCppGrammarPattern,
    Unknown,
}
impl FailoverReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auth => "auth",
            Self::AuthPermanent => "auth_permanent",
            Self::Billing => "billing",
            Self::RateLimit => "rate_limit",
            Self::UpstreamRateLimit => "upstream_rate_limit",
            Self::UpstreamBlocked => "upstream_blocked",
            Self::RegionBlocked => "region_blocked",
            Self::Overloaded => "overloaded",
            Self::ServerError => "server_error",
            Self::Timeout => "timeout",
            Self::SslCertVerification => "ssl_cert_verification",
            Self::ContextOverflow => "context_overflow",
            Self::PayloadTooLarge => "payload_too_large",
            Self::ImageTooLarge => "image_too_large",
            Self::ImageCorrupt => "image_corrupt",
            Self::ModelNotFound => "model_not_found",
            Self::ProviderPolicyBlocked => "provider_policy_blocked",
            Self::DataPolicyDenied => "data_policy_denied",
            Self::ContentPolicyBlocked => "content_policy_blocked",
            Self::GuardrailBlocked => "guardrail_blocked",
            Self::ModelEntitlement => "model_entitlement",
            Self::IncompleteResponse => "incomplete_response",
            Self::FormatError => "format_error",
            Self::RoleAlternation => "role_alternation",
            Self::InvalidEncryptedContent => "invalid_encrypted_content",
            Self::MultimodalToolContentUnsupported => "multimodal_tool_content_unsupported",
            Self::ReasoningMandatory => "reasoning_mandatory",
            Self::ReasoningConfiguration => "reasoning_configuration",
            Self::ThinkingSignature => "thinking_signature",
            Self::LongContextTier => "long_context_tier",
            Self::OauthLongContextBetaForbidden => "oauth_long_context_beta_forbidden",
            Self::LlamaCppGrammarPattern => "llama_cpp_grammar_pattern",
            Self::Unknown => "unknown",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "auth" => Self::Auth,
            "auth_permanent" => Self::AuthPermanent,
            "billing" => Self::Billing,
            "rate_limit" => Self::RateLimit,
            "upstream_rate_limit" => Self::UpstreamRateLimit,
            "upstream_blocked" => Self::UpstreamBlocked,
            "region_blocked" => Self::RegionBlocked,
            "overloaded" => Self::Overloaded,
            "server_error" => Self::ServerError,
            "timeout" => Self::Timeout,
            "ssl_cert_verification" => Self::SslCertVerification,
            "context_overflow" => Self::ContextOverflow,
            "payload_too_large" => Self::PayloadTooLarge,
            "image_too_large" => Self::ImageTooLarge,
            "image_corrupt" => Self::ImageCorrupt,
            "model_not_found" => Self::ModelNotFound,
            "provider_policy_blocked" => Self::ProviderPolicyBlocked,
            "data_policy_denied" => Self::DataPolicyDenied,
            "content_policy_blocked" => Self::ContentPolicyBlocked,
            "guardrail_blocked" => Self::GuardrailBlocked,
            "model_entitlement" => Self::ModelEntitlement,
            "incomplete_response" => Self::IncompleteResponse,
            "format_error" => Self::FormatError,
            "role_alternation" => Self::RoleAlternation,
            "invalid_encrypted_content" => Self::InvalidEncryptedContent,
            "multimodal_tool_content_unsupported" => Self::MultimodalToolContentUnsupported,
            "reasoning_mandatory" => Self::ReasoningMandatory,
            "reasoning_configuration" => Self::ReasoningConfiguration,
            "thinking_signature" => Self::ThinkingSignature,
            "long_context_tier" => Self::LongContextTier,
            "oauth_long_context_beta_forbidden" => Self::OauthLongContextBetaForbidden,
            "llama_cpp_grammar_pattern" => Self::LlamaCppGrammarPattern,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }
}
#[derive(Clone)]
pub struct Classification {
    pub reason: FailoverReason,
    pub retryable: Option<bool>,
    pub should_compress: Option<bool>,
    pub should_rotate_credential: Option<bool>,
    pub should_fallback: Option<bool>,
    pub message: Option<String>,
    pub error_context: Option<Arguments>,
}
#[derive(Clone)]
pub enum ToolDecision {
    ToolBlock {
        message: String,
    },
    RequestApproval {
        message: Option<String>,
        rule_key: Option<String>,
    },
}
#[derive(Clone)]
pub enum TurnAction {
    BlockTurn { message: String },
    AddContext { text: String },
}
#[derive(Clone)]
pub enum GatewayAction {
    Skip { reason: Option<String> },
    RewriteText { text: String },
    Allow,
}
#[derive(Clone)]
pub enum Action {
    Tool(ToolDecision),
    Turn(TurnAction),
    Gateway(GatewayAction),
    ModifyArgs {
        patch: Arguments,
    },
    ReplaceOutput(String),
    ReplaceResult(String),
    ModelOutput(String),
    ContinueTurn {
        message: String,
    },
    Classification(Classification),
    Notice(String),
    Handled {
        reply: Option<String>,
    },
    TranscriptionOverrides {
        model: Option<String>,
        language: Option<String>,
        prompt: Option<String>,
    },
    SkipSkills,
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ToolBlock {
        message: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct RequestApproval {
        message: Option<String> => null,
        rule_key: Option<String> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ReplaceOutput {
        text: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ReplaceResult {
        text: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct BlockTurn {
        message: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct AddContext {
        text: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ContinueTurn {
        message: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Notice {
        text: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Skip {
        reason: Option<String> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct RewriteText {
        text: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Handled {
        reply: Option<String> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct TranscriptionOverrides {
        model: Option<String> => null,
        language: Option<String> => null,
        prompt: Option<String> => null,
    }
}
