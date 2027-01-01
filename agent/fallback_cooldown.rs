//! Per-session fallback and entitlement state. Supply Unix and monotonic times separately.
use super::error_classifier::{FailoverReason, CODEX_ACCOUNT_MODEL_ENTITLEMENT_MARKER};
use std::collections::HashSet;

fn limited(reason: Option<FailoverReason>) -> bool {
    matches!(
        reason,
        Some(
            FailoverReason::RateLimit | FailoverReason::Billing | FailoverReason::UpstreamRateLimit
        )
    )
}

pub fn provider_reset_delay(reset_at: Option<f64>, now: f64) -> Option<f64> {
    reset_at
        .map(|t| t - now)
        .filter(|d| d.is_finite() && *d > 0.0)
}

#[derive(Default, Debug, Clone)]
pub struct Route {
    pub provider: String,
    pub model: String,
    /// Canonical URL from the host's route identity normalization.
    pub base_url: String,
}

#[derive(Default)]
pub struct FallbackCooldown {
    pub primary: Option<Route>,
    pub activated: bool,
    pub pre_agent_fallback: bool,
    pub rate_limited_until: f64,
    pub backoff_count: u32,
    rejected: HashSet<(String, String)>,
}

impl FallbackCooldown {
    pub fn fallback_chain_exhausted(
        &mut self,
        configured: bool,
        reason: Option<FailoverReason>,
        clock: f64,
    ) -> bool {
        if configured && !limited(reason) {
            self.rate_limited_until = self.rate_limited_until.max(clock + 5.0);
        }
        false
    }

    pub fn switch_deferred_by_reset(
        &self,
        reason: Option<FailoverReason>,
        reset_at: Option<f64>,
        now: f64,
        threshold: f64,
    ) -> bool {
        limited(reason)
            && !self.activated
            && provider_reset_delay(reset_at, now).is_some_and(|delay| delay < threshold)
    }

    pub fn on_primary_route(&self, live: &Route) -> bool {
        self.primary.as_ref().is_some_and(|p| {
            !p.provider.trim().is_empty()
                && p.provider.trim().eq_ignore_ascii_case(live.provider.trim())
                && p.model.trim() == live.model.trim()
                && p.base_url.trim().trim_end_matches('/')
                    == live.base_url.trim().trim_end_matches('/')
        })
    }

    pub fn arm_rate_limit_cooldown(
        &mut self,
        live: &Route,
        reason: Option<FailoverReason>,
        reset_at: Option<f64>,
        now: f64,
        clock: f64,
    ) -> Option<u64> {
        if !limited(reason) || self.activated && !self.on_primary_route(live) {
            return None;
        }
        let count = self.backoff_count;
        self.backoff_count = count.saturating_add(1);
        let delay = provider_reset_delay(reset_at, now)
            .map(|d| d.ceil() as u64)
            .unwrap_or_else(|| (60_u64 << count.min(8)).min(14400));
        self.rate_limited_until = clock + delay as f64;
        Some(delay)
    }

    pub fn mark_entitlement_rejected_model(
        &mut self,
        live: &Route,
        status: Option<u16>,
        message: &str,
        has_alternative: bool,
        emit: impl FnOnce(String),
    ) -> bool {
        let provider = live.provider.trim().to_ascii_lowercase();
        let model = live.model.trim();
        if has_alternative
            || status != Some(400)
            || provider.is_empty()
            || model.is_empty()
            || !message
                .to_lowercase()
                .contains(CODEX_ACCOUNT_MODEL_ENTITLEMENT_MARKER)
        {
            return false;
        }
        if self.rejected.insert((provider.clone(), model.into())) {
            emit(format!("This account cannot use {model} via {provider}. Skipping it until restart. Use /model to select another model."));
        }
        true
    }

    pub fn is_entitlement_rejected(&self, provider: &str, model: &str, normalized: &str) -> bool {
        let slug = provider.trim().to_ascii_lowercase();
        [model, normalized]
            .iter()
            .any(|m| self.rejected.contains(&(slug.clone(), m.trim().into())))
    }

    pub fn primary_still_benched(
        &self,
        clock: f64,
        normalized: &str,
        known_non_chat: bool,
    ) -> bool {
        if self.pre_agent_fallback {
            return true;
        }
        let Some(p) = &self.primary else { return false };
        self.activated
            && (self.rate_limited_until > clock
                || !p.model.trim().is_empty()
                    && (known_non_chat
                        || self.is_entitlement_rejected(&p.provider, &p.model, normalized)))
    }
}

pub const FALLBACK_EXHAUSTED_COOLDOWN_S: f64 = 5.0;

crate::native::inputs::fields! {
    @module option_inputs;
    Rt {
        base_url,
    }
}

crate::native::inputs::normalized! {
    Rt {
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}
