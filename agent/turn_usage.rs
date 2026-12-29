//! Count usage once per accepted or discarded API response. Context calibration uses accepted responses only.
use super::usage_pricing::{normalize_usage, CanonicalUsage};
use crate::persistence::{
    conversation::usage::{UsageDelta, UsageRepository},
    core::identity::SessionId,
};
use serde_json::Value;
use std::collections::VecDeque;

#[derive(Default, Debug)]
pub struct SessionUsage {
    pub session_api_calls: u64,
    pub session_prompt_tokens: i64,
    pub session_completion_tokens: i64,
    pub session_total_tokens: i64,
    pub totals: CanonicalUsage,
    pub last_turn_usage: Option<CanonicalUsage>,
    pub last_response_reasoning_tokens: i64,
    pub last_prompt_size_tokens: i64,
    pub awaiting_real_usage_after_compression: bool,
    pub pending_verification: bool,
    pub threshold_tokens: i64,
    pub compression_attempts: u32,
    pub history: VecDeque<(f64, i64)>,
}

pub struct Receipt<'a> {
    pub session_id: &'a str,
    pub task: &'a str,
    pub source: Option<&'a str>,
    pub provider: &'a str,
    pub mode: &'a str,
    pub accepted: bool,
    pub api_duration: f64,
    /// Set only by the local stream owner on a synthetic response already counted.
    pub already_settled: bool,
    pub cache_event: Option<&'a Value>,
}

#[derive(Debug)]
pub struct ResponseUsageOutcome {
    pub compression_attempts: u32,
    pub rearmed: bool,
    pub pending: Option<(SessionId, UsageDelta)>,
}
impl ResponseUsageOutcome {
    /// Keep a failed write available for retry without counting the response again.
    pub fn queue_usage<R: UsageRepository>(&mut self, store: &R) -> Result<bool, R::Error> {
        let Some((session, delta)) = &self.pending else {
            return Ok(false);
        };
        store.queue_usage(session.clone(), delta.clone())?;
        self.pending = None;
        Ok(true)
    }
}

impl SessionUsage {
    pub fn add_session_usage(&mut self, usage: &CanonicalUsage) {
        self.session_prompt_tokens = self
            .session_prompt_tokens
            .saturating_add(usage.prompt_tokens());
        self.session_completion_tokens = self
            .session_completion_tokens
            .saturating_add(usage.tokens.output_tokens);
        self.session_total_tokens = self
            .session_total_tokens
            .saturating_add(usage.total_tokens());
        self.totals.add(usage);
    }

    pub fn record_response_usage(
        &mut self,
        response: &Value,
        r: Receipt<'_>,
    ) -> ResponseUsageOutcome {
        let mut out = ResponseUsageOutcome {
            compression_attempts: self.compression_attempts,
            rearmed: false,
            pending: None,
        };
        if r.already_settled {
            return out;
        }
        self.session_api_calls = self.session_api_calls.saturating_add(1);
        let raw = &response["usage"];
        let usage = normalize_usage(raw, r.provider, r.mode);
        self.last_response_reasoning_tokens = usage.tokens.reasoning_tokens;
        if raw.as_object().is_some_and(|v| !v.is_empty()) {
            self.add_session_usage(&usage);
            if self.history.len() >= 256 {
                self.history.pop_front();
            }
            self.history
                .push_back((r.api_duration, usage.tokens.output_tokens));
            if r.accepted {
                let mut context = usage.clone();
                let initial = raw["initial_prompt_tokens"].as_i64().filter(|v| *v > 0);
                if let Some(n) = initial {
                    let cached = raw["initial_cached_tokens"]
                        .as_i64()
                        .unwrap_or(0)
                        .clamp(0, n);
                    context.tokens.input_tokens = n - cached;
                    context.tokens.cache_read_tokens = cached;
                }
                let prompt = initial.unwrap_or_else(|| usage.prompt_tokens());
                if self.compression_attempts > 0
                    && self.pending_verification
                    && prompt > 0
                    && prompt < self.threshold_tokens
                {
                    self.compression_attempts = 0;
                    out.compression_attempts = 0;
                    out.rearmed = true;
                }
                self.last_prompt_size_tokens = prompt;
                self.last_turn_usage = Some(context);
            }
        }
        if r.accepted {
            self.awaiting_real_usage_after_compression = false;
            self.pending_verification = false;
        }
        if !r.session_id.is_empty() {
            let delta = UsageDelta {
                tokens: usage.tokens,
                api_call_count: 1,
                source: r.source.map(str::to_owned),
                task: r.task.into(),
                prompt_cache_clock: r.cache_event.filter(|v| !v.is_null()).map(Value::to_string),
            };
            out.pending = Some((r.session_id.into(), delta));
        }
        out
    }
}
