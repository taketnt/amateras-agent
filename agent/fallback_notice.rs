//! Surface a pending fallback exactly once on a foreground turn.
use super::error_classifier::FailoverReason;
pub const FALLBACK_STATUS_KIND: &str = "fallback";

pub fn fallback_reason_text(reason: Option<FailoverReason>) -> String {
    use FailoverReason::*;
    match reason {
        Some(Auth) => "authentication failed".into(),
        Some(AuthPermanent) => "authentication permanently failed".into(),
        Some(Billing) => "billing or quota exhausted".into(),
        Some(RateLimit) => "rate limit".into(),
        Some(UpstreamRateLimit) => "upstream model rate limit".into(),
        Some(Overloaded) => "provider overloaded".into(),
        Some(ServerError) => "provider server error".into(),
        Some(Timeout) => "request timeout".into(),
        Some(SslCertVerification) => "TLS certificate verification failed".into(),
        Some(ContextOverflow) => "context window exceeded".into(),
        Some(PayloadTooLarge) => "request payload too large".into(),
        Some(ImageTooLarge) => "image payload too large".into(),
        Some(ModelNotFound) => "model not found".into(),
        Some(ProviderPolicyBlocked) => "provider policy blocked the request".into(),
        Some(ContentPolicyBlocked) => "content policy blocked the request".into(),
        Some(RegionBlocked) => "provider does not serve this region".into(),
        Some(FormatError) => "request format rejected".into(),
        Some(RoleAlternation) => "adjacent same-role messages rejected".into(),
        Some(InvalidEncryptedContent) => "encrypted reasoning state rejected".into(),
        Some(MultimodalToolContentUnsupported) => "multimodal tool content unsupported".into(),
        Some(ThinkingSignature) => "thinking signature rejected".into(),
        Some(LongContextTier) => "long-context tier unavailable".into(),
        Some(OauthLongContextBetaForbidden) => "OAuth long-context beta unavailable".into(),
        Some(LlamaCppGrammarPattern) => "grammar pattern rejected".into(),
        Some(Unknown) => "provider failure".into(),
        Some(r) => r.as_str().replace('_', " "),
        None => "provider failure".into(),
    }
}

#[derive(Default)]
pub struct FallbackNotice {
    trigger: Option<(Option<FailoverReason>, String)>,
    hidden: Option<String>,
}

impl FallbackNotice {
    /// Scrub known credentials first, then apply the host's general redaction policy before storing.
    pub fn record_fallback_trigger(
        &mut self,
        reason: Option<FailoverReason>,
        error: &str,
        secrets: &[&str],
        redact: impl FnOnce(&str) -> String,
    ) {
        let mut safe = error.to_owned();
        let mut keys: Vec<_> = secrets
            .iter()
            .copied()
            .filter(|key| !key.is_empty())
            .collect();
        keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
        for key in keys {
            safe = safe.replace(key, "[REDACTED]");
        }
        self.trigger = Some((reason, redact(&safe)));
    }

    pub fn fallback_trigger_text(&mut self, reason: Option<FailoverReason>) -> String {
        let label = fallback_reason_text(reason);
        let Some((key, text)) = self.trigger.take() else {
            return label;
        };
        if key != reason || reason.is_none() {
            return label;
        }
        let mut detail = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if detail.is_empty() {
            return label;
        }
        if detail.chars().count() > 200 {
            detail = format!(
                "{}…",
                detail.chars().take(199).collect::<String>().trim_end()
            );
        }
        format!("{label}: {detail}")
    }

    pub fn announce_fallback_switch(&mut self, notice: String, hidden: bool) -> Option<String> {
        self.hidden = None;
        if hidden {
            self.hidden = Some(notice);
            None
        } else {
            Some(notice)
        }
    }

    pub fn surface_hidden_fallback(&mut self, hidden: bool, active: bool) -> Option<String> {
        if hidden {
            return None;
        }
        self.hidden.take().filter(|_| active)
    }

    pub fn announce_primary_restored(
        &mut self,
        model: &str,
        provider: &str,
        previous_model: &str,
        previous_provider: &str,
        hidden: bool,
    ) -> Option<String> {
        if self.hidden.take().is_some() || hidden {
            return None;
        }
        Some(format!("✅ Primary model restored: {model} via {provider}; fallback {previous_model} via {previous_provider} is no longer active."))
    }
}

pub const FALLBACK_DETAIL_MAX_CHARS: usize = 200;
