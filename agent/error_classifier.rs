//! Structured provider failures. Classification never contacts a provider.
use super::error_classifier_missing_model::names_missing_model;
use serde_json::{json, Value};
pub const CODEX_ACCOUNT_MODEL_ENTITLEMENT_MARKER: &str =
    "model is not supported when using codex with a chatgpt account";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
}

use FailoverReason::*;
pub const TRANSIENT_REASONS: &[FailoverReason] = &[Timeout, Overloaded, ServerError];
pub const POLICY_REFUSAL_REASONS: &[FailoverReason] =
    &[DataPolicyDenied, ContentPolicyBlocked, GuardrailBlocked];

#[derive(Clone, Debug)]
pub struct ClassifiedError {
    pub reason: FailoverReason,
    pub status_code: Option<u16>,
    pub provider: String,
    pub model: String,
    pub message: String,
    pub error_context: Value,
    pub retryable: bool,
    pub should_compress: bool,
    pub should_rotate_credential: bool,
    pub should_fallback: bool,
}
impl ClassifiedError {
    pub fn is_auth(&self) -> bool {
        matches!(self.reason, Auth | AuthPermanent)
    }
    pub fn billing_unverified(&self) -> bool {
        self.error_context["billing_unverified"] == true
    }
}

const BILLING_PATTERNS: &[&str] = &[
    "insufficient credits",
    "insufficient_quota",
    "insufficient balance",
    "credit balance",
    "credits exhausted",
    "credits have been exhausted",
    "requires available credits",
    "account balance is too low",
    "no usable credits",
    "top up your credits",
    "payment required",
    "billing hard limit",
    "exceeded your current quota",
    "account is deactivated",
    "plan does not include",
    "out of extra usage",
    "out of funds",
    "run out of funds",
    "balance_depleted",
    "insufficient funds",
    "can only afford",
    "budget limit exceeded",
    "hard billing limit",
];
const LONG_QUOTA_WINDOW_PATTERNS: &[&str] = &[
    "tokens per day",
    "daily limit",
    "daily quota",
    "weekly usage limit",
    "weekly limit",
    "reached your session usage limit",
];
const QUOTA_WINDOW_PATTERNS: &[&str] = &[
    "quota exceeded",
    "quota_exceeded",
    "upgrade for higher limits",
];
const ACCOUNT_WALL_PATTERNS: &[&str] = &[
    "key limit exceeded",
    "spending limit",
    "budget limit",
    "requires a subscription",
    "upgrade for access",
];
const BILLING_ERROR_CODES: &[&str] = &[
    "insufficient_quota",
    "billing_not_active",
    "payment_required",
    "insufficient_credits",
    "no_usable_credits",
    "balance_depleted",
    "model_not_supported_on_free_tier",
    "member_spend_cap_exceeded",
    "terminal_quota_exhausted",
    "credit_balance_exhausted",
    "organization_spend_limit_exceeded",
    "organization_usage_limit_exceeded",
    "project_spend_limit_exceeded",
    "insufficient_credits_for_paid_model",
];
const RATE_LIMIT_PATTERNS: &[&str] = &[
    "rate limit",
    "rate_limit",
    "too many requests",
    "throttled",
    "requests per minute",
    "tokens per minute",
    "requests per day",
    "try again in",
    "please retry after",
    "rate increased too quickly",
    "throttlingexception",
    "too many concurrent requests",
    "servicequotaexceededexception",
    "throttling",
];
const OVERLOADED_PATTERNS: &[&str] = &[
    "overloaded",
    "temporarily overloaded",
    "service is temporarily overloaded",
    "service may be temporarily overloaded",
    "server is overloaded",
    "server overloaded",
    "server overload",
    "server_overload",
    "service overloaded",
    "service is overloaded",
    "upstream overloaded",
    "currently overloaded",
    "upstream model provider is temporarily unavailable. please try again in a moment.",
    "at capacity",
    "over capacity",
];
const USAGE_LIMIT_PATTERNS: &[&str] = &[
    "usage limit",
    "quota",
    "limit exceeded",
    "key limit exceeded",
];
const USAGE_LIMIT_TRANSIENT_SIGNALS: &[&str] = &[
    "try again",
    "retry",
    "resets at",
    "reset in",
    "resets in",
    "reset after",
    "available in",
    "wait",
    "requests remaining",
    "periodic",
    "window",
    "per minute",
    "per second",
];
const PAYLOAD_TOO_LARGE_PATTERNS: &[&str] = &[
    "request entity too large",
    "payload too large",
    "error code: 413",
    "request_too_large",
    "request exceeds the maximum size",
];
const IMAGE_TOO_LARGE_PATTERNS: &[&str] = &[
    "image exceeds",
    "image too large",
    "image_too_large",
    "image size exceeds",
    "image dimensions exceed",
    "dimensions exceed max allowed size",
    "max allowed size: 8000",
    "media exceeds",
    "media too large",
    "patches after processing",
    "streamreadconstraints.getmaxstringlength",
];
const IMAGE_CORRUPT_PATTERNS: &[&str] = &[
    "invalid png image",
    "invalid jpeg image",
    "base64 string of provided image cannot be decoded",
    "downloaded response does not contain a valid jpg, png, webp, or ico image",
];
const MULTIMODAL_TOOL_CONTENT_PATTERNS: &[&str] = &[
    "text is not set",
    "tool message content must be a string",
    "tool content must be a string",
    "tool message must be a string",
    "expected string, got list",
    "expected string, got array",
    "tool_call.content must be string",
    "tool.content.str",
    "input should be a valid string",
    "chatcompletionrequesttoolmessagecontent",
];
const MEMORY_CEILING_PATTERNS: &[&str] = &[
    "memory guard",
    "memory limit exceeded",
    "memory_guard_tier",
    "dynamic ceiling",
    "memory ceiling",
    "available memory",
    "out of memory",
    "insufficient memory",
    "prefill would require",
    "predicted peak would",
    "prefill safety cap",
    "metal_cap",
];
const CONTEXT_OVERFLOW_ERROR_CODES: &[&str] =
    &["context_length_exceeded", "context_window_exceeded"];
const MEMORY_CEILING_ERROR_CODES: &[&str] = &[
    "prefill_memory_exceeded",
    "prefill_memory_aborted",
    "omlx_prefill_memory_exceeded",
];
const TGI_OVERFLOW_PATTERNS: &[&str] = &[
    "`inputs` tokens + `max_new_tokens`",
    "`inputs` must have less than",
];
const CONTEXT_OVERFLOW_PATTERNS: &[&str] = &[
    "context length",
    "context size",
    "maximum context",
    "token limit",
    "too many tokens",
    "reduce the length",
    "exceeds the limit",
    "context window",
    "prompt is too long",
    "prompt exceeds max length",
    "max_tokens",
    "maximum number of tokens",
    "exceeds the max_model_len",
    "max_model_len",
    "prompt length",
    "input is too long",
    "maximum model length",
    "context length exceeded",
    "truncating input",
    "slot context",
    "n_ctx_slot",
    "超过最大长度",
    "上下文长度",
    "tokens in request more than max tokens allowed",
    "input is too long",
    "max input token",
    "input token",
    "exceeds the maximum number of input tokens",
    "maximum allowed input length",
    "exceeds maximum input length",
    "range of input length should be",
    "input too long: model context limit",
    "configured input limit",
    "must be less than max_seq_len",
];
const ROUTE_MODEL_REJECTION_PATTERNS: &[&str] = &[
    "model is not supported",
    "model_not_supported",
    "does not support this model",
    "is not supported when using",
    "not supported with this",
    "not supported for this account",
];
const INVALID_MESSAGE_BODY_PATTERNS: &[&str] = &[
    "must have non-empty content",
    "messages must have non-empty",
    "invalid_request_body",
    "text content blocks must be non-empty",
    "content field is required",
    "messages: at least one message is required",
];
const ROLE_ALTERNATION_PATTERNS: &[&str] = &[
    "roles must alternate",
    "role must alternate",
    "must alternate between",
    "consecutive user messages",
    "consecutive messages with the same role",
    "consecutive messages of the same role",
    "same role in a row",
    "multiple user messages in a row",
    "adjacent messages with the same role",
];
const MALFORMED_TOOL_ARGS_PATTERNS: &[&str] = &[
    "invalid tool call arguments",
    "invalid tool_call arguments",
    "invalid tool_calls arguments",
    "invalid function call arguments",
    "invalid function_call arguments",
    "tool call arguments are invalid",
    "tool_call arguments are invalid",
    "function call arguments are invalid",
    "function_call arguments are invalid",
];
const REQUEST_VALIDATION_PATTERNS: &[&str] = &[
    "unknown parameter",
    "unsupported parameter",
    "unrecognized request argument",
    "invalid_request_error",
    "unknown_parameter",
    "unsupported_parameter",
];
const PARAM_REJECTION_WORDS: &[&str] = &["not supported", "unsupported", "unknown", "unrecognized"];
const THINKING_MUTATION_WORDS: &[&str] = &[
    "signature",
    "cannot be modified",
    "must remain as they were",
];
const PROVIDER_POLICY_BLOCKED_PATTERNS: &[&str] = &[
    "no endpoints available matching your guardrail",
    "no endpoints available matching your data policy",
    "no endpoints found matching your data policy",
];
const ACCOUNT_POLICY_BLOCK_PATTERNS: &[&str] = &["blocked for a previous policy violation"];
const CONTENT_POLICY_BLOCKED_PATTERNS: &[&str] = &[
    "flagged for possible cybersecurity risk",
    "trusted access for cyber",
    "violates our usage policies",
    "violates openai's usage policies",
    "your request was flagged by",
    "prompt was flagged by our safety",
    "responses cannot be generated due to safety",
    "content_filter",
    "responsibleaipolicyviolation",
    "new_sensitive",
    "content exists risk",
    "data may contain inappropriate content",
    "data_inspection_failed",
];
const PROMPT_INJECTION_GUARDRAIL_PATTERNS: &[&str] = &["prompt injection patterns detected"];
const AUTH_PATTERNS: &[&str] = &[
    "invalid api key",
    "invalid_api_key",
    "gateway_auth_failed",
    "authentication",
    "unauthorized",
    "error code: 401",
    "forbidden",
    "invalid token",
    "token expired",
    "token revoked",
    "access denied",
    "access token has been revoked",
    "failed to extract accountid from token",
];
const EMPTY_PROVIDER_RESPONSE_PATTERNS: &[&str] = &[
    "returned an empty response",
    "empty response despite retries",
    "provider returned an empty response",
    "model returning empty responses",
    "empty response stream",
];
const TIMEOUT_MESSAGE_PATTERNS: &[&str] = &[
    "timed out",
    "turn timed out",
    "request timed out",
    "deadline exceeded",
    "operation timed out",
    "upstream timed out",
];
const CONNECTION_MESSAGE_PATTERNS: &[&str] = &[
    "connection refused",
    "econnrefused",
    "no route to host",
    "network is unreachable",
    "network unreachable",
    "name or service not known",
    "temporary failure in name resolution",
    "nodename nor servname provided",
    "getaddrinfo failed",
    "getaddrinfo enotfound",
    "eai_again",
    "fetch failed",
    "failed to fetch",
    "upstream connect error",
];
const TRANSPORT_TYPE_MARKERS: &[&str] = &["Connection", "Timeout", "DNS", "SSL"];
const SERVER_DISCONNECT_PATTERNS: &[&str] = &[
    "server disconnected",
    "peer closed connection",
    "connection reset by peer",
    "connection was closed",
    "network connection lost",
    "unexpected eof",
    "incomplete chunked read",
];
const PREMATURE_CLOSE_PATTERNS: &[&str] = &[
    "connection reset",
    "response ended prematurely",
    "remoteprotocolerror",
    "localprotocolerror",
];
const SSL_CERT_VERIFY_PATTERNS: &[&str] = &[
    "certificate verify failed",
    "certificate_verify_failed",
    "unable to get local issuer certificate",
    "self-signed certificate",
    "self signed certificate",
    "certificate has expired",
    "hostname mismatch, certificate is not valid",
    "unable to verify the first certificate",
];
const SSL_TRANSIENT_PATTERNS: &[&str] = &[
    "bad record mac",
    "ssl alert",
    "tls alert",
    "ssl handshake failure",
    "tlsv1 alert",
    "sslv3 alert",
    "bad_record_mac",
    "ssl_alert",
    "tls_alert",
    "tls_alert_internal_error",
    "[ssl:",
];
const UPSTREAM_BLOCKED_PATTERNS: &[&str] = &[
    "your request was blocked",
    "request blocked",
    "sorry, you have been blocked",
    "enable javascript and cookies to continue",
    "cdn-cgi/challenge-platform",
    "cf-browser-verification",
    "challenge-error-text",
    "__cf_chl",
    "cf-error-details",
    "attention required! | cloudflare",
    "unable to load site",
    "cloudflare ray id",
];
const REGION_BLOCKED_CODES: &[&str] = &["unsupported_country_region_territory"];
const REGION_BLOCKED_PATTERNS: &[&str] = &[
    "unsupported_country_region_territory",
    "country, region, or territory not supported",
    "not available in your country",
    "not available in your region",
    "not supported in your region",
    "user location is not supported",
    "region is not supported",
];
const REASONING_REQUIRED_MARKERS: &[&str] = &[
    "mandatory",
    "cannot be disabled",
    "can't be disabled",
    "must be enabled",
    "is required",
    "always enabled",
    "cannot be turned off",
];
const REASONING_LEVEL_REJECTION_MARKERS: &[&str] = &["must be one of", "invalid value for"];
const REASONING_CONFLICT_MARKERS: &[&str] = &[
    "conflicting values",
    "both provided",
    "mutually exclusive",
    "cannot be used together",
];
const STREAM_RENDER_ERROR_PATTERNS: &[&str] = &[
    "error rendering",
    "rendering prompt",
    "jinja template",
    "jinja render",
];
const CONNECT_REFUSAL_PATTERNS: &[&str] = &[
    "all connection attempts failed",
    "connection refused",
    "connectionrefused",
    "econnrefused",
    "connection aborted",
    "connection reset by peer",
    "no route to host",
    "network is unreachable",
    "network unreachable",
    "upstream connect error",
];
const CREDENTIAL_VERDICT_WORDS: &[&str] = &[
    "revoked",
    "invalid api key",
    "invalid_api_key",
    "invalid token",
    "expired",
    "deactivated",
];
const AUTH_400: &[&str] = &[
    "incorrect api key provided",
    "api key not valid",
    "api_key_invalid",
    "no connected db",
    "no api key passed in",
];
fn has(text: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|p| text.contains(*p))
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
}
fn wall(m: &str) -> bool {
    has(m, BILLING_PATTERNS)
        || has(m, QUOTA_WINDOW_PATTERNS)
        || has(m, LONG_QUOTA_WINDOW_PATTERNS)
        || has(m, ACCOUNT_WALL_PATTERNS)
}
pub fn names_quota_exhaustion(text: &str) -> bool {
    let m = text.to_lowercase();
    !has(&m, OVERLOADED_PATTERNS)
        && (m.contains("usage_limit_reached")
            || wall(&m)
            || (has(&m, USAGE_LIMIT_PATTERNS) && !has(&m, RATE_LIMIT_PATTERNS)))
}
pub fn is_workspace_reasoning_rejection(text: &str) -> bool {
    has(
        &text.to_lowercase(),
        &[
            "reasoning_effort_not_allowed",
            "reasoning level isn't available for the selected model in your workspace",
        ],
    )
}
fn near_reasoning(text: &str, markers: &[&str]) -> bool {
    let lower = text.to_lowercase();
    lower.match_indices("reasoning").any(|(i, _)| {
        let before = lower[..i].chars().count();
        let near = lower
            .chars()
            .skip(before.saturating_sub(48))
            .take(before.min(48) + 115)
            .collect::<String>();
        has(&near, markers)
    })
}
pub fn is_reasoning_level_rejection(text: &str) -> bool {
    near_reasoning(text, REASONING_LEVEL_REJECTION_MARKERS)
}
pub fn is_reasoning_required_rejection(text: &str) -> bool {
    is_reasoning_level_rejection(text) || near_reasoning(text, REASONING_REQUIRED_MARKERS)
}
pub fn is_reasoning_field_rejection(text: &str) -> bool {
    near_reasoning(text, PARAM_REJECTION_WORDS) || near_reasoning(text, REASONING_CONFLICT_MARKERS)
}

fn reset_at(e: &Value, body: &Value, now: f64) -> Option<f64> {
    for p in [e, body, &body["error"]] {
        for k in ["reset_at", "resets_at", "retry_after", "resets_in_seconds"] {
            if let Some(n) = number(&p[k]) {
                if k == "retry_after" || k == "resets_in_seconds" {
                    return Some(now + n);
                }
                let n = if n > 1e12 { n / 1000.0 } else { n };
                if n > now {
                    return Some(n);
                }
            }
        }
    }
    for p in [&e["headers"], &e["response"]["headers"]] {
        if let Some(entries) = p.as_object() {
            for (key, v) in entries {
                if let Some(n) = number(v) {
                    if key.eq_ignore_ascii_case("retry-after") {
                        return Some(now + n);
                    }
                    if key.eq_ignore_ascii_case("x-ratelimit-reset") {
                        return Some(if n > now { n } else { now + n });
                    }
                }
            }
        }
    }
    use super::provider_error_resets::{body_reset, vendor_reset};
    [e, body, &body["error"]]
        .iter()
        .find_map(|p| body_reset(p, now, false).map(|(t, _)| t))
        .or_else(|| {
            [
                &e["headers"],
                &e["response"]["headers"],
                &body["metadata"]["headers"],
                &body["error"]["metadata"]["headers"],
            ]
            .iter()
            .find_map(|h| vendor_reset(h, now))
        })
}

/// The host supplies an exception envelope with message, body, status_code, headers, type
/// and optional session sizing evidence. The clock argument is Unix seconds.
pub fn classify_api_error(e: &Value, provider: &str, model: &str, now: f64) -> ClassifiedError {
    let body = if e["body"].is_object() {
        &e["body"]
    } else if e["response"]["body"].is_object() {
        &e["response"]["body"]
    } else {
        e
    };
    let inner = if body["error"].is_object() {
        &body["error"]
    } else {
        body
    };
    let status = [
        &e["status_code"],
        &e["response"]["status_code"],
        &body["status_code"],
        &inner["code"],
        &body["code"],
    ]
    .into_iter()
    .find_map(|v| {
        v.as_u64()
            .or_else(|| v.as_str()?.parse().ok())
            .filter(|n| (100..600).contains(n))
    })
    .map(|n| n as u16);
    let code = [
        text(inner, "code"),
        text(body, "code"),
        text(inner, "type"),
        text(inner, "status"),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or("")
    .to_lowercase();
    let code = code.as_str();
    let raw = e.as_str().unwrap_or_else(|| text(e, "message"));
    let message = [
        text(inner, "message"),
        text(body, "detail"),
        text(body, "error"),
        raw,
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or("")
    .to_owned();
    let m = format!(
        "{} {} {} {} {}",
        raw,
        message,
        code,
        text(inner, "detail"),
        text(&inner["metadata"], "raw")
    )
    .to_lowercase();
    let m = m.as_str();
    let p = provider.trim().to_lowercase();
    let status_num = status.unwrap_or_default();
    let reset = reset_at(e, body, now);
    let transient = reset.is_some() || has(m, USAGE_LIMIT_TRANSIENT_SIGNALS);
    let capacity = has(m, MEMORY_CEILING_PATTERNS) || MEMORY_CEILING_ERROR_CODES.contains(&code);
    let context = has(m, CONTEXT_OVERFLOW_PATTERNS)
        || has(m, TGI_OVERFLOW_PATTERNS)
        || CONTEXT_OVERFLOW_ERROR_CODES.contains(&code)
        || code == "max_tokens_exceeded";
    let policy = has(m, PROVIDER_POLICY_BLOCKED_PATTERNS);
    let unavailable =
        names_missing_model(m) || matches!(code, "model_not_available" | "invalid_model");
    let billing = BILLING_ERROR_CODES.contains(&code);
    let rate = has(m, RATE_LIMIT_PATTERNS);
    let overloaded = has(m, OVERLOADED_PATTERNS);
    let payload = has(m, PAYLOAD_TOO_LARGE_PATTERNS) && !m.contains("tokens")
        || (m.contains("request")
            && has(m, &[" bytes", " mb", " mib"])
            && has(m, &["too large", "exceed", "too big"]));
    let malformed = has(m, MALFORMED_TOOL_ARGS_PATTERNS);
    let validation = has(m, REQUEST_VALIDATION_PATTERNS)
        || matches!(code, "unknown_parameter" | "unsupported_parameter");
    let image = if has(m, IMAGE_TOO_LARGE_PATTERNS) {
        Some(ImageTooLarge)
    } else if has(m, IMAGE_CORRUPT_PATTERNS) {
        Some(ImageCorrupt)
    } else if has(m, MULTIMODAL_TOOL_CONTENT_PATTERNS) {
        Some(MultimodalToolContentUnsupported)
    } else {
        None
    };
    let upstream = text(inner, "message")
        .trim()
        .eq_ignore_ascii_case("provider returned error")
        && (p == "openrouter"
            || inner["metadata"].get("raw").is_some()
            || inner["metadata"].get("provider_name").is_some());
    let large = |frac: f64, tokens: u64, count: u64| {
        let size = e["approx_tokens"].as_u64().unwrap_or(0);
        let window = e["context_window"].as_u64().unwrap_or(0);
        (window > 0 && size as f64 >= frac * window as f64)
            || size >= tokens
            || e["num_messages"].as_u64().unwrap_or(0) >= count
    };
    let reason = match status_num {
        _ if code == "data_policy_denied" => DataPolicyDenied,
        _ if has(m, CONTENT_POLICY_BLOCKED_PATTERNS) || e["prompt_blocked"] == true => {
            ContentPolicyBlocked
        }
        _ if has(m, PROMPT_INJECTION_GUARDRAIL_PATTERNS) => GuardrailBlocked,
        _ if has(m, ACCOUNT_POLICY_BLOCK_PATTERNS) => ProviderPolicyBlocked,
        400 if m.contains("thinking_signature_invalid") => InvalidEncryptedContent,
        400 if m.contains("thinking") && has(m, THINKING_MUTATION_WORDS) => ThinkingSignature,
        429 if m.contains("extra usage") && m.contains("long context") => LongContextTier,
        400 if m.contains("long context beta") && m.contains("not yet available") => {
            OauthLongContextBetaForbidden
        }
        400 if has(
            m,
            &[
                "error parsing grammar",
                "json-schema-to-grammar",
                "unable to generate parser",
            ],
        ) && !m.contains("no user query found") =>
        {
            LlamaCppGrammarPattern
        }
        400 | 422 if image.is_some() => image.unwrap_or(FormatError),
        400 if m.contains(CODEX_ACCOUNT_MODEL_ENTITLEMENT_MARKER) => ModelEntitlement,
        400 if has(
            m,
            &[
                "invalid_encrypted_content",
                "could not decrypt the provided encrypted_content",
                "conflicting authenticated continuation identities",
                "encrypted content could not be decrypted",
            ],
        ) || m.contains("encrypted content for item")
            && m.contains("could not be verified") =>
        {
            InvalidEncryptedContent
        }
        400 | 403 if is_workspace_reasoning_rejection(m) => ReasoningConfiguration,
        400 if is_reasoning_level_rejection(m)
            || is_reasoning_field_rejection(m)
            || m.contains("reasoning is mandatory") =>
        {
            ReasoningMandatory
        }
        400 if malformed => FormatError,
        400 if has(m, ROLE_ALTERNATION_PATTERNS) => RoleAlternation,
        400 if payload => PayloadTooLarge,
        400 if has(m, AUTH_400) && !upstream => Auth,
        400 if (validation && code != "invalid_request_error")
            || has(m, INVALID_MESSAGE_BODY_PATTERNS)
            || code == "invalid_request_body" =>
        {
            FormatError
        }
        400 if has(m, ROUTE_MODEL_REJECTION_PATTERNS) && m.contains("account") => ModelEntitlement,
        400 | 500 | 502 | 503 | 529 if capacity => Overloaded,
        500 | 502 if validation => FormatError,
        400 | 500 | 502 | 503 | 529 if context => ContextOverflow,
        400 | 404 if policy => ProviderPolicyBlocked,
        400 | 404 if unavailable => ModelNotFound,
        400 if rate => RateLimit,
        400 if has(m, BILLING_PATTERNS) => Billing,
        400 if message.chars().count() < 30 && large(0.4, 80000, 80) => ContextOverflow,
        401 if has(m, CONNECT_REFUSAL_PATTERNS) => Timeout,
        401 if has(m, CREDENTIAL_VERDICT_WORDS) => Auth,
        401 if m.contains("too many concurrent requests") => Overloaded,
        401 => Auth,
        402 if has(m, USAGE_LIMIT_PATTERNS) && has(m, USAGE_LIMIT_TRANSIENT_SIGNALS) => RateLimit,
        402 => Billing,
        403 if has(m, REGION_BLOCKED_PATTERNS) || REGION_BLOCKED_CODES.contains(&code) => {
            RegionBlocked
        }
        403 if matches!(code, "permission_error" | "permission_denied") => ProviderPolicyBlocked,
        403 | 404 if billing || wall(m) => Billing,
        403 if has(m, UPSTREAM_BLOCKED_PATTERNS) => UpstreamBlocked,
        403 if code == "upstream_unavailable" => Overloaded,
        403 if reset.is_some() => RateLimit,
        403 => Auth,
        404 => Unknown,
        408 => Timeout,
        413 if payload => PayloadTooLarge,
        413 if has(m, &["token", "(tpm)"]) => ContextOverflow,
        413 if rate => RateLimit,
        413 => PayloadTooLarge,
        422 if has(m, TGI_OVERFLOW_PATTERNS) => ContextOverflow,
        429 if billing => Billing,
        429 if overloaded => Overloaded,
        429 if upstream => UpstreamRateLimit,
        429 if !transient
            && (has(m, LONG_QUOTA_WINDOW_PATTERNS) || names_quota_exhaustion(m) && !rate) =>
        {
            Billing
        }
        429 => RateLimit,
        400..=499 => FormatError,
        503 | 529 => Overloaded,
        500..=599 => ServerError,
        _ if billing => Billing,
        _ if matches!(
            code,
            "resource_exhausted" | "rate_limit_exceeded" | "throttled" | "rate_limit_error"
        ) =>
        {
            RateLimit
        }
        _ if code == "invalid_encrypted_content" => InvalidEncryptedContent,
        _ if matches!(code, "api_error" | "server_error" | "internal") => ServerError,
        _ if capacity || code == "unavailable" => Overloaded,
        _ if payload => PayloadTooLarge,
        _ if has(m, ROLE_ALTERNATION_PATTERNS) => RoleAlternation,
        _ if has(m, STREAM_RENDER_ERROR_PATTERNS) => FormatError,
        _ if image.is_some() => image.unwrap_or(Unknown),
        _ if overloaded => Overloaded,
        _ if names_quota_exhaustion(m) && !transient => Billing,
        _ if rate || has(m, USAGE_LIMIT_PATTERNS) => RateLimit,
        _ if has(m, EMPTY_PROVIDER_RESPONSE_PATTERNS) => ServerError,
        _ if context => ContextOverflow,
        _ if has(m, AUTH_PATTERNS) => Auth,
        _ if policy => ProviderPolicyBlocked,
        _ if unavailable => ModelNotFound,
        _ if has(m, SSL_CERT_VERIFY_PATTERNS) => SslCertVerification,
        _ if has(m, SERVER_DISCONNECT_PATTERNS)
            && large(0.6, 120000, 200)
            && e["reasoning_model"] != true =>
        {
            ContextOverflow
        }
        _ if has(m, TIMEOUT_MESSAGE_PATTERNS)
            || has(m, CONNECTION_MESSAGE_PATTERNS)
            || has(m, SSL_TRANSIENT_PATTERNS)
            || has(m, PREMATURE_CLOSE_PATTERNS)
            || has(m, SERVER_DISCONNECT_PATTERNS)
            || has(text(e, "type"), TRANSPORT_TYPE_MARKERS)
            || crate::native::failure::is_a(text(e, "type"), "OSError")
            || code == "deadline_exceeded" =>
        {
            Timeout
        }
        _ => Unknown,
    };
    let abort = matches!(
        reason,
        Auth | AuthPermanent
            | Billing
            | ModelNotFound
            | ModelEntitlement
            | UpstreamBlocked
            | RegionBlocked
            | FormatError
            | RoleAlternation
            | SslCertVerification
            | ContentPolicyBlocked
            | ProviderPolicyBlocked
            | GuardrailBlocked
    );
    let mut ctx = json!({"reason":reason.as_str(),"code":code,"status_code":status});
    if reason == RateLimit {
        let headers = super::retry_utils::provider_headers(e);
        if let Some(state) = super::rate_limit_tracker::parse(headers, provider, now) {
            ctx["rate_limits"] = state.report(now)
        }
        if let Some(s) = super::provider_error_resets::unified_status(headers).filter(|s| {
            matches!(
                s.as_str(),
                "allowed" | "allowed_warning" | "blocked" | "rejected"
            )
        }) {
            ctx["unified_status"] = json!(s)
        }
        if let Some(at) = reset {
            ctx["reset_at"] = json!(at);
        }
    }
    if reason == UpstreamRateLimit {
        ctx["upstream_provider"] = inner["metadata"]["provider_name"].clone();
    }
    if reason == Billing && m.contains("out of extra usage") {
        ctx["billing_unverified"] = json!(true);
        ctx["possible_content_filter"] = json!(true);
    }
    ClassifiedError {
        reason,
        status_code: status,
        provider: p,
        model: model.into(),
        message,
        error_context: ctx,
        retryable: !abort && !matches!(reason, DataPolicyDenied | ReasoningConfiguration),
        should_compress: matches!(reason, ContextOverflow | PayloadTooLarge | LongContextTier),
        should_rotate_credential: matches!(reason, Billing | RateLimit | ModelEntitlement)
            || reason == Auth && status_num != 403,
        should_fallback: (abort || matches!(reason, RateLimit | UpstreamRateLimit))
            && !(reason == FormatError && malformed),
    }
}

pub const ORDERED_HINT_FLAGS: &[&str] = &[
    "retryable",
    "should_compress",
    "should_rotate_credential",
    "should_fallback",
];

pub const ORDERED_RESET_HEADERS: &[&str] = &[
    "retry-after",
    "Retry-After",
    "x-ratelimit-reset",
    "X-RateLimit-Reset",
];

pub const ORDERED_UNSUPPORTED_PARAM_MARKERS: &[&str] = &[
    "unsupported parameter",
    "unsupported_parameter",
    "not supported",
    "does not support",
    "doesn't support",
    "is deprecated for this model",
    "unknown parameter",
    "unrecognized request argument",
    "unrecognized parameter",
    "invalid parameter",
    "extra inputs are not permitted",
    "invalid option: expected one of",
];

pub fn matches_transport_error_types(value: &str) -> bool {
    matches!(
        value,
        "ReadTimeout"
            | "ConnectTimeout"
            | "PoolTimeout"
            | "ConnectError"
            | "RemoteProtocolError"
            | "ConnectionError"
            | "ConnectionResetError"
            | "ConnectionAbortedError"
            | "BrokenPipeError"
            | "TimeoutError"
            | "ReadError"
            | "ServerDisconnectedError"
            | "SSLError"
            | "SSLZeroReturnError"
            | "SSLWantReadError"
            | "SSLWantWriteError"
            | "SSLEOFError"
            | "SSLSyscallError"
            | "APIConnectionError"
            | "APITimeoutError"
    )
}

pub const ORDERED_FREE_TIER_REFUSAL_PATTERNS: &[&str] = &[
    "model_not_supported_on_free_tier",
    "not available on the free tier",
    "isn't available on the free tier",
];

pub const ORDERED_MOA_ADAPTER_SHAPE_BUGS: &[&str] = &[
    "'types.SimpleNamespace' object is not iterable",
    "'types.SimpleNamespace' object has no attribute 'index'",
];

pub fn lookup_provider_code_families(key: &str) -> Option<&'static str> {
    match key {
        "openai-codex" => Some("openai"),
        "google" | "google-gemini" | "google-ai-studio" | "vertex" | "google-vertex" => {
            Some("gemini")
        }
        _ => None,
    }
}

crate::native::patterns::compiled!(
    BYTE_SIZE_OVERFLOW_PATTERN,
    r#"exceed|too large|too big|payload is below"#
);

crate::native::patterns::compiled!(
    TOKEN_COUNT_PATTERN,
    r#"\(tpm\)|\b(?:\d[\d,]*[km]?\s*tokens?|tokens?\s*(?:per minute|/min|limit)|too many tokens|prompt is too long|(?:maximum )?context (?:length|size)|maximum context)\b"#
);

crate::native::patterns::compiled!(
    BYTE_QUANTITY_PATTERN,
    r#"\b\d+(?:\.\d+)?\s*(?:bytes?|[kmg]i?b)\b"#
);

crate::native::patterns::compiled!(
    ACCOUNT_GATING_TAIL_PATTERN,
    r#"is not supported (?:when using|for) this account"#
);

crate::native::patterns::compiled!(
    CONNECT_TO_UPSTREAM_PATTERN,
    r#"\b(?:cannot|can't|could not|couldn't|unable to|failed to) connect to (?:the )?(?:upstream|backend|host|server|origin|endpoint|deployment)\b"#
);

crate::native::inputs::fields! {
    Args {
        reason,
    }
    Body {
        code,
        error,
        error_args ["errorArgs"],
        error_message ["errorMessage"],
    }
    Metadata {
        provider_name,
        raw,
    }
    Payload {
        error => {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        image_url,
    }
    Result {
        error_context,
        reason,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Detail {
        input,
        loc,
        message,
        type_field ["type"],
    }
    Parsed {
        reason,
    }
}

crate::native::inputs::required! {
    Fallback {
        retry_after,
    }
    Parsed {
        reason,
    }
    Refusal {
        reason,
        retry_after,
    }
    Result {
        error_context,
    }
    Verdict {
        reason,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Body {
        error ["error"],
    }
    Hints {
        retryable ["retryable"],
    }
    Metadata {
        provider_name ["provider_name"],
        raw ["raw"],
    }
    Msg {
        content_length ["content-length"],
        encrypted_content ["encrypted_content"],
        grok ["grok"],
        invalid ["invalid"],
        invalid_encrypted_content ["invalid_encrypted_content"],
        json_schema_to_grammar ["json-schema-to-grammar"],
        reasoning_effort_not_allowed ["reasoning_effort_not_allowed"],
        redacted_thinking ["redacted_thinking"],
        template ["template"],
        thinking ["thinking"],
        usage_limit_reached ["usage_limit_reached"],
    }
    Near {
        unsupported ["unsupported"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ErrorObj {
        code_or_type ["code", "type"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Err {
        message || "",
        metadata,
        type_field ["type"] || "",
    }
    ErrObj {
        message || "",
        metadata => {},
    }
    ErrorObj {
        code,
        message,
        status,
        type_field ["type"] || "",
    }
    Hints {
        should_fallback,
    }
    Holder {
        display_message,
    }
    Image {
        url,
    }
    Verdict {
        error_context || {},
        should_fallback,
    }
}

crate::native::inputs::assign! {
    Context {
        set_display_message ["display_message"],
    }
    Ctx {
        set_reset_at ["reset_at"],
    }
    Extra {
        set_hook_declines_rotation ["hook_declines_rotation"] => true,
        set_quota_exhausted ["quota_exhausted"] => true,
        set_route_rejects_model ["route_rejects_model"] => true,
        set_statusless_structured ["statusless_structured"] => true,
        set_transport ["transport"],
    }
    Hints {
        set_retryable ["retryable"] => false,
    }
    Verdict {
        set_error_context ["error_context"],
    }
}

crate::native::inputs::checks! {
    Detail {
        type_is_not_string_type ["type"] ne => "string_type",
    }
    Hints {
        has_should_fallback ["should_fallback"] truthy,
    }
}

crate::native::inputs::normalized! {
    Body {
        detail_strip_lower ["detail"] trim_lower true true => "",
        message_lower ["message"] lower true true => "",
    }
    Err {
        message_lower ["message"] lower true true => "",
        message_strip_lower ["message"] trim_lower true true => "",
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
    ErrObj {
        message_lower ["message"] lower true true => "",
    }
}
