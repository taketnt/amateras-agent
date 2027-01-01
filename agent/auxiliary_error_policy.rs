//! Auxiliary retry policy. These decisions never invoke providers or refresh credentials.
use super::auxiliary_call_outcome::is_cancellation;
use super::error_classifier::{
    classify_api_error, ClassifiedError, FailoverReason, POLICY_REFUSAL_REASONS, TRANSIENT_REASONS,
};
use serde_json::{json, Value};
use FailoverReason::*;

pub const AUTH_ERROR: &str = "auth error";
pub const PAYMENT_ERROR: &str = "payment error";
pub const MODEL_INCOMPATIBLE: &str = "model incompatible with route";
pub const MODEL_NOT_FOUND: &str = "model not found";
const REQUEST_SHAPE: &[FailoverReason] = &[
    FormatError,
    RoleAlternation,
    MultimodalToolContentUnsupported,
    ReasoningMandatory,
    LlamaCppGrammarPattern,
    ImageTooLarge,
    ImageCorrupt,
    InvalidEncryptedContent,
    ThinkingSignature,
    ContextOverflow,
    PayloadTooLarge,
    OauthLongContextBetaForbidden,
];

pub struct Failure<'a> {
    pub error: &'a Value,
    pub verdict: &'a ClassifiedError,
    pub rejects_parameter: bool,
}

pub fn classify_attempt(error: &Value, provider: &str, model: &str, now: f64) -> ClassifiedError {
    let slug = provider.trim().to_ascii_lowercase();
    if is_cancellation(error) {
        return ClassifiedError {
            reason: Unknown,
            status_code: None,
            provider: slug,
            model: model.into(),
            message: error["message"].as_str().unwrap_or("").into(),
            error_context: json!({"interrupted":true}),
            retryable: false,
            should_compress: false,
            should_rotate_credential: false,
            should_fallback: false,
        };
    }
    classify_api_error(error, if slug == "auto" { "" } else { &slug }, model, now)
}

pub fn same_provider_retry(v: &ClassifiedError) -> bool {
    TRANSIENT_REASONS.contains(&v.reason) && v.retryable
}
pub fn auth_refresh(v: &ClassifiedError) -> bool {
    v.reason == Auth && v.should_rotate_credential
}
pub fn same_key_retry(v: &ClassifiedError) -> bool {
    v.reason == RateLimit && v.retryable && v.error_context["quota_exhausted"] != true
}
pub fn resend_cannot_help(v: &ClassifiedError) -> bool {
    POLICY_REFUSAL_REASONS.contains(&v.reason)
        || v.reason == ReasoningConfiguration
        || v.error_context["interrupted"] == true
}
pub fn benches_provider(v: &ClassifiedError) -> bool {
    v.reason == Billing || v.error_context["quota_exhausted"] == true
}
pub fn fallback_label(f: &Failure<'_>, rung_spent: bool) -> Option<String> {
    let v = f.verdict;
    let c = &v.error_context;
    if c["hook_declines_fallback"] == true || c["interrupted"] == true {
        return None;
    }
    if benches_provider(v) {
        return Some(PAYMENT_ERROR.into());
    }
    let structured =
        (c["statusless_structured"] == true).then(|| String::from("structured provider error"));
    let label = match v.reason {
        Timeout if c["transport"] == "connection" => "connection error",
        Timeout => "request timed out",
        Auth | AuthPermanent => AUTH_ERROR,
        RateLimit | UpstreamRateLimit => "rate limit",
        ModelNotFound => MODEL_NOT_FOUND,
        ModelEntitlement => MODEL_INCOMPATIBLE,
        IncompleteResponse => "invalid provider response",
        Overloaded => "provider overloaded",
        ServerError => "server error",
        LongContextTier => "long context tier",
        ContentPolicyBlocked => return None,
        _ if !(v.retryable || v.should_fallback) => return None,
        reason
            if f.rejects_parameter
                || REQUEST_SHAPE.contains(&reason) && c["route_rejects_model"] != true =>
        {
            if !rung_spent {
                return if f.rejects_parameter {
                    None
                } else {
                    structured
                };
            }
            MODEL_INCOMPATIBLE
        }
        _ if c["route_rejects_model"] == true => MODEL_INCOMPATIBLE,
        reason if v.should_fallback => return Some(reason.as_str().replace('_', " ")),
        _ => return structured,
    };
    Some(label.into())
}

pub fn ladder_accepts(f: &Failure<'_>, rung_spent: bool) -> bool {
    f.verdict.should_rotate_credential || fallback_label(f, rung_spent).is_some()
}
pub fn stream_negotiation_reraises(v: &ClassifiedError) -> bool {
    TRANSIENT_REASONS.contains(&v.reason)
        || matches!(
            v.reason,
            Auth | AuthPermanent
                | RateLimit
                | UpstreamRateLimit
                | ProviderPolicyBlocked
                | SslCertVerification
        )
        || v.status_code == Some(429)
        || benches_provider(v)
        || v.error_context.get("welcome_refusal").is_some()
        || resend_cannot_help(v)
}

#[test]
fn quota_and_welcome_refusal_are_not_stream_errors() {
    let error = json!({"message":"failed"});
    let mut verdict = classify_attempt(&error, "auto", "test", 0.);
    verdict.reason = Unknown;
    verdict.error_context = json!({"welcome_refusal":false});
    assert!(stream_negotiation_reraises(&verdict));
    verdict.error_context = json!({"quota_exhausted":true});
    let failure = Failure {
        error: &error,
        verdict: &verdict,
        rejects_parameter: false,
    };
    assert_eq!(
        fallback_label(&failure, false).as_deref(),
        Some("payment error")
    );
    assert!(stream_negotiation_reraises(&verdict));
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Context {
        hook_declines_fallback,
        route_rejects_model,
        statusless_structured,
        transport,
    }
}

crate::native::inputs::checks! {
    Context {
        has_hook_declines_fallback ["hook_declines_fallback"] truthy,
        has_route_rejects_model ["route_rejects_model"] truthy,
    }
}
