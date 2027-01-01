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
    pub estimated_cost_usd: f64,
    /// Priced responses counted by this process. A reopened session with a stored
    /// estimate starts at 1; only `cost_status` is persisted.
    pub priced_api_calls: u64,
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
        let input = ResponseUsage::new(&response["usage"], r.provider, r.mode, "", &Value::Null);
        self.count(&input, r.api_duration);
        if r.accepted {
            out.rearmed = self.accept(&input);
            out.compression_attempts = self.compression_attempts;
        }
        if !r.session_id.is_empty() {
            let delta = UsageDelta {
                source: r.source.map(str::to_owned),
                task: r.task.into(),
                prompt_cache_clock: r.cache_event.filter(|v| !v.is_null()).map(Value::to_string),
                ..input.delta()
            };
            out.pending = Some((r.session_id.into(), delta));
        }
        out
    }

    fn count(&mut self, input: &ResponseUsage, seconds: f64) {
        self.session_api_calls = self.session_api_calls.saturating_add(1);
        if let Some(amount) = input.amount_usd {
            let next = self.estimated_cost_usd + amount;
            if next.is_finite() {
                self.estimated_cost_usd = next;
                self.priced_api_calls = self.priced_api_calls.saturating_add(1);
            }
        }
        self.last_response_reasoning_tokens = input.usage.tokens.reasoning_tokens;
        if input.reported {
            self.add_session_usage(&input.usage);
            if self.history.len() >= 256 {
                self.history.pop_front();
            }
            self.history
                .push_back((seconds, input.usage.tokens.output_tokens));
        }
    }

    /// Count a returned response before deciding whether it will be replayed.
    /// A failed durable write must not allow a subsequent tool dispatch.
    pub(crate) fn book(
        &mut self,
        input: &ResponseUsage,
        seconds: f64,
        store: Option<&mut crate::persistence::sqlite::conversation::sessions::Store>,
    ) -> Result<(), String> {
        if let Some(db) = store {
            db.record_usage(&input.delta(), &input.model, input.amount_usd)?;
        }
        self.count(input, seconds);
        Ok(())
    }

    /// Only a response retained by the conversation may change the context
    /// estimate. This never advances the ledger a second time.
    pub(crate) fn accept(&mut self, input: &ResponseUsage) -> bool {
        let pending = self.pending_verification;
        self.awaiting_real_usage_after_compression = false;
        self.pending_verification = false;
        if !input.reported {
            return false;
        }
        let mut context = input.usage.clone();
        let prompt = match input.initial {
            Some((n, cached)) => {
                context.tokens.input_tokens = n - cached;
                context.tokens.cache_read_tokens = cached;
                n
            }
            None => context.prompt_tokens(),
        };
        let rearmed = self.compression_attempts > 0
            && pending
            && prompt > 0
            && prompt < self.threshold_tokens;
        if rearmed {
            self.compression_attempts = 0;
        }
        self.last_prompt_size_tokens = prompt;
        self.last_turn_usage = Some(context);
        rearmed
    }

    pub fn snapshot(&self) -> Value {
        let t = &self.totals.tokens;
        serde_json::json!({
            "api_call_count":self.session_api_calls,
            "estimated_cost_usd":(self.priced_api_calls>0).then_some(self.estimated_cost_usd),
            "cost_status":if self.priced_api_calls>0 {"estimated"} else {"unknown"},
            "input_tokens":t.input_tokens,
            "output_tokens":t.output_tokens,
            "cache_read_tokens":t.cache_read_tokens,
            "cache_write_tokens":t.cache_write_tokens,
            "reasoning_tokens":t.reasoning_tokens,
            "prompt_tokens":self.session_prompt_tokens,
            "total_tokens":self.session_total_tokens
        })
    }
}

/// Owned, normalized counters. Do not keep the raw envelope, provider
/// configuration, cache keys, or reasoning text in the accounting path.
#[derive(Debug, Default)]
pub struct ResponseUsage {
    pub(crate) usage: CanonicalUsage,
    model: String,
    amount_usd: Option<f64>,
    reported: bool,
    initial: Option<(i64, i64)>,
}

impl ResponseUsage {
    pub fn from_response(response: &Value, options: &Value) -> Self {
        let field = |key: &str| {
            options[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| response[key].as_str())
                .unwrap_or_default()
        };
        Self::new(
            &response["usage"],
            field("provider"),
            options["api_mode"].as_str().unwrap_or_default(),
            field("model"),
            options,
        )
    }

    fn new(raw: &Value, provider: &str, mode: &str, model: &str, options: &Value) -> Self {
        let initial = raw["initial_prompt_tokens"]
            .as_i64()
            .filter(|n| *n > 0)
            .map(|n| {
                (
                    n,
                    raw["initial_cached_tokens"]
                        .as_i64()
                        .unwrap_or(0)
                        .clamp(0, n),
                )
            });
        // An arbitrary object or a multiline diagnostic is not a model ID.
        let model = model.trim();
        let model = if model.len() <= 256 && !model.chars().any(char::is_control) {
            model.to_owned()
        } else {
            String::new()
        };
        let usage = normalize_usage(raw, provider, mode);
        let amount_usd = super::usage_pricing::response_cost(raw, &usage, options);
        Self {
            usage,
            amount_usd,
            reported: raw.as_object().is_some_and(|v| !v.is_empty()),
            model,
            initial,
        }
    }

    fn delta(&self) -> UsageDelta {
        UsageDelta {
            tokens: self.usage.tokens.clone(),
            api_call_count: 1,
            ..Default::default()
        }
    }
}

crate::native::inputs::required! {
    AggSlot {
        model,
    }
    UsageDict {
        cache_read_tokens,
        cache_write_tokens,
        completion_tokens,
        prompt_tokens,
        total_tokens,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AggSlot {
        base_url,
        model,
        provider,
    }
}

#[cfg(test)]
mod response_ledger_tests {
    use super::*;
    use serde_json::json;

    fn measured(raw: Value) -> ResponseUsage {
        ResponseUsage::from_response(&json!({"usage":raw}), &Value::Null)
    }
    fn record(raw: Value) -> SessionUsage {
        let mut state = SessionUsage::default();
        let input = measured(raw);
        state.book(&input, 1., None).unwrap();
        state.accept(&input);
        state
    }
    fn waiting() -> SessionUsage {
        SessionUsage {
            awaiting_real_usage_after_compression: true,
            pending_verification: true,
            last_prompt_size_tokens: 123,
            threshold_tokens: 100,
            compression_attempts: 3,
            ..Default::default()
        }
    }
    fn receipt() -> Receipt<'static> {
        Receipt {
            session_id: "session",
            task: "reply",
            provider: "local",
            mode: "chat_completions",
            source: Some("cli"),
            accepted: true,
            api_duration: 0.5,
            already_settled: false,
            cache_event: None,
        }
    }
    #[test]
    fn usage_less_attempt_counts_only_the_call() {
        for raw in [
            Value::Null,
            json!({}),
            json!(false),
            json!("unknown"),
            json!([]),
        ] {
            let a = record(raw);
            assert_eq!(a.session_api_calls, 1);
            assert_eq!(a.session_total_tokens, 0);
            assert!(a.history.is_empty());
            assert!(a.last_turn_usage.is_none());
        }
    }

    #[test]
    fn cached_prompt_is_not_double_counted() {
        let a = record(json!({"prompt_tokens":80,"completion_tokens":12,
            "prompt_tokens_details":{"cached_tokens":50,"cache_write_tokens":10}}));
        let s = a.snapshot();
        assert_eq!(s["input_tokens"], 20);
        assert_eq!(s["cache_read_tokens"], 50);
        assert_eq!(s["cache_write_tokens"], 10);
        assert_eq!(s["prompt_tokens"], 80);
        assert_eq!(s["total_tokens"], 92);
    }

    #[test]
    fn anthropic_caches_are_additive() {
        let r = ResponseUsage::from_response(
            &json!({"usage":{"input_tokens":20,"cache_read_input_tokens":3,
            "cache_creation_input_tokens":2,"output_tokens":5}}),
            &json!({"provider":"anthropic"}),
        );
        assert_eq!(r.usage.prompt_tokens(), 25);
        assert_eq!(r.usage.total_tokens(), 30);
    }

    #[test]
    fn codex_details_apply_only_to_their_category() {
        let r = ResponseUsage::from_response(
            &json!({"usage":{"input_tokens":20,
            "input_tokens_details":{"cached_tokens":10,"cache_write_tokens":2},
            "output_tokens":10,"output_tokens_details":{"reasoning_tokens":4}}}),
            &json!({"api_mode":"codex_responses"}),
        );
        assert_eq!(r.usage.tokens.input_tokens, 8);
        assert_eq!(r.usage.tokens.reasoning_tokens, 4);
        assert_eq!(r.usage.total_tokens(), 30);
    }

    #[test]
    fn reasoning_is_a_subset_of_output() {
        let a = record(json!({"prompt_tokens":60,"completion_tokens":50,
            "completion_tokens_details":{"reasoning_tokens":40}}));
        assert_eq!(a.session_total_tokens, 110);
        assert_eq!(a.last_response_reasoning_tokens, 40);
        assert_eq!(a.snapshot()["reasoning_tokens"], 40);
    }

    #[test]
    fn missing_usage_clears_last_reasoning_only() {
        let mut a = record(
            json!({"completion_tokens":10,"completion_tokens_details":{"reasoning_tokens":8}}),
        );
        a.book(&ResponseUsage::default(), 0., None).unwrap();
        assert_eq!(a.last_response_reasoning_tokens, 0);
        assert_eq!(a.totals.tokens.reasoning_tokens, 8);
    }

    #[test]
    fn invalid_token_counts_do_not_subtract() {
        let a = record(json!({"input_tokens":-3,"output_tokens":true,"cached_tokens":"99"}));
        assert_eq!(a.session_total_tokens, 0);
        assert_eq!(a.session_api_calls, 1);
    }

    #[test]
    fn counters_saturate_without_wrapping() {
        let input = measured(json!({"input_tokens":i64::MAX,"output_tokens":i64::MAX}));
        let mut a = SessionUsage {
            session_api_calls: u64::MAX,
            ..Default::default()
        };
        for _ in 0..2 {
            a.book(&input, 0., None).unwrap();
        }
        assert_eq!(a.session_api_calls, u64::MAX);
        assert_eq!(a.session_total_tokens, i64::MAX);
        assert_eq!(a.totals.tokens.input_tokens, i64::MAX);
    }

    #[test]
    fn known_zero_is_not_an_unknown_estimate() {
        assert!(record(Value::Null).snapshot()["estimated_cost_usd"].is_null());
        let a = record(json!({"cost":0})).snapshot();
        assert_eq!(a["estimated_cost_usd"], 0.);
        assert_eq!(a["cost_status"], "estimated");
    }

    #[test]
    fn invalid_prices_are_not_trusted() {
        for v in [
            json!("-1"),
            json!("NaN"),
            json!("inf"),
            json!(true),
            json!({}),
        ] {
            assert_eq!(measured(json!({"cost_usd":v})).amount_usd, None);
        }
    }

    #[test]
    fn rates_are_never_taken_from_the_reply() {
        let r = ResponseUsage::from_response(
            &json!({"usage":{"input_tokens":2000000},
            "pricing":{"input_cost_per_million":30}}),
            &Value::Null,
        );
        assert_eq!(r.amount_usd, None);
    }

    #[test]
    fn local_zero_rate_is_known_for_nonzero_usage() {
        let r = ResponseUsage::from_response(
            &json!({"usage":{"input_tokens":1}}),
            &json!({"pricing":{"input_cost_per_million":0}}),
        );
        assert_eq!(r.amount_usd, Some(0.));
    }

    #[test]
    fn output_rate_does_not_bill_reasoning_twice() {
        let r = ResponseUsage::from_response(
            &json!({"usage":{"output_tokens":500000,
            "output_tokens_details":{"reasoning_tokens":200000}}}),
            &json!({"pricing":{"output_cost_per_million":2}}),
        );
        assert_eq!(r.amount_usd, Some(1.));
    }

    #[test]
    fn reported_price_overrides_local_rates() {
        let r = ResponseUsage::from_response(
            &json!({"usage":{"input_tokens":1000000,
            "cost_usd":"0.75","cost":2}}),
            &json!({"pricing":{"input_cost_per_million":1}}),
        );
        assert_eq!(r.amount_usd, Some(0.75));
    }

    #[test]
    fn partial_price_coverage_is_visible() {
        let mut a = record(json!({"cost":"0.25"}));
        a.book(&measured(json!({"prompt_tokens":7})), 0., None)
            .unwrap();
        a.book(&measured(json!({"cost_usd":0.5})), 0., None)
            .unwrap();
        let s = a.snapshot();
        assert_eq!(a.priced_api_calls, 2);
        assert_eq!(s["cost_status"], "estimated");
        assert_eq!(s["api_call_count"], 3);
        assert_eq!(s["estimated_cost_usd"], 0.75);
    }

    #[test]
    fn no_infinite_sum_is_exported() {
        let mut a = record(json!({"cost":f64::MAX}));
        a.book(&measured(json!({"cost":f64::MAX})), 0., None)
            .unwrap();
        assert_eq!(a.priced_api_calls, 1);
        assert!(a.estimated_cost_usd.is_finite());
    }

    #[test]
    fn preferred_route_is_local() {
        let r = ResponseUsage::from_response(
            &json!({"model":"from-server"}),
            &json!({"model":"configured"}),
        );
        assert_eq!(r.model, "configured");
    }

    #[test]
    fn missing_route_uses_response_model() {
        let r = ResponseUsage::from_response(&json!({"model":"model-A"}), &json!({"model":""}));
        assert_eq!(r.model, "model-A");
    }

    #[test]
    fn unbounded_or_multiline_model_labels_are_ignored() {
        for name in ["a\nb".to_string(), "x".repeat(257), "a\0b".to_string()] {
            let r = ResponseUsage::from_response(&json!({"model":name}), &Value::Null);
            assert_eq!(r.model, "");
        }
    }

    #[test]
    fn usage_object_does_not_retain_unrelated_fields() {
        let r = ResponseUsage::from_response(
            &json!({"usage":{"secret":"secret-value"},"content":"secret-value"}),
            &json!({"api_key":"secret-value"}),
        );
        assert!(!format!("{r:?}").contains("secret-value"));
    }

    #[test]
    fn discarded_response_does_not_rearm() {
        let mut a = waiting();
        a.book(&measured(json!({"prompt_tokens":30})), 0.4, None)
            .unwrap();
        assert!(a.pending_verification && a.awaiting_real_usage_after_compression);
        assert_eq!(a.last_prompt_size_tokens, 123);
        assert_eq!(a.session_total_tokens, 30);
        assert_eq!(a.compression_attempts, 3);
    }

    #[test]
    fn accepted_response_under_threshold_rearms_once() {
        let mut a = waiting();
        let r = measured(json!({"prompt_tokens":99}));
        a.book(&r, 0., None).unwrap();
        assert!(a.accept(&r));
        assert!(!a.accept(&r));
        assert_eq!(a.session_api_calls, 1);
        assert_eq!(a.compression_attempts, 0);
        assert!(!a.pending_verification);
    }

    #[test]
    fn at_threshold_does_not_rearm() {
        let mut a = waiting();
        assert!(!a.accept(&measured(json!({"prompt_tokens":100}))));
        assert_eq!(a.compression_attempts, 3);
        assert!(!a.pending_verification);
    }

    #[test]
    fn absent_usage_unlatches_without_fabricating_a_prompt() {
        let mut a = waiting();
        assert!(!a.accept(&ResponseUsage::default()));
        assert!(!a.awaiting_real_usage_after_compression);
        assert!(!a.pending_verification);
        assert_eq!(a.last_prompt_size_tokens, 123);
    }

    #[test]
    fn initial_prompt_is_only_the_context_anchor() {
        let a = record(
            json!({"prompt_tokens":200,"initial_prompt_tokens":60,"initial_cached_tokens":10}),
        );
        assert_eq!(a.session_prompt_tokens, 200);
        assert_eq!(a.last_prompt_size_tokens, 60);
        let ctx = a.last_turn_usage.unwrap();
        assert_eq!(ctx.tokens.input_tokens, 50);
        assert_eq!(ctx.tokens.cache_read_tokens, 10);
    }

    #[test]
    fn initial_cache_is_bounded_by_prompt() {
        for (reported, actual) in [(-1, 0), (61, 60)] {
            let a = record(json!({"initial_prompt_tokens":60,"initial_cached_tokens":reported}));
            assert_eq!(a.last_turn_usage.unwrap().tokens.cache_read_tokens, actual);
        }
    }

    #[test]
    fn history_is_bounded_and_keeps_latest() {
        let mut a = SessionUsage::default();
        for n in 0..300 {
            a.book(&measured(json!({"completion_tokens":n})), n as f64, None)
                .unwrap();
        }
        assert_eq!(a.history.len(), 256);
        assert_eq!(a.history.front(), Some(&(44., 44)));
        assert_eq!(a.history.back(), Some(&(299., 299)));
    }

    #[test]
    fn already_settled_receipt_has_no_side_effects() {
        let mut a = waiting();
        let r = a.record_response_usage(
            &json!({"usage":{"input_tokens":99}}),
            Receipt {
                already_settled: true,
                ..receipt()
            },
        );
        assert!(r.pending.is_none());
        assert_eq!(a.session_api_calls, 0);
        assert!(a.pending_verification);
    }

    #[test]
    fn queue_preserves_route_and_clock_for_discarded_response() {
        let mut a = waiting();
        let clock = json!({"generation":3});
        let r = a.record_response_usage(
            &json!({"usage":{"input_tokens":9}}),
            Receipt {
                cache_event: Some(&clock),
                accepted: false,
                ..receipt()
            },
        );
        let (sid, d) = r.pending.unwrap();
        assert_eq!(sid.0, "session");
        assert_eq!(d.source.as_deref(), Some("cli"));
        assert_eq!(d.prompt_cache_clock, Some(clock.to_string()));
        assert_eq!(d.api_call_count, 1);
        assert_eq!(d.tokens.input_tokens, 9);
        assert_eq!(d.task, "reply");
        assert!(a.pending_verification);
    }

    #[test]
    fn anonymous_receipt_is_counted_but_not_queued() {
        let mut a = SessionUsage::default();
        let r = a.record_response_usage(
            &json!({}),
            Receipt {
                session_id: "",
                ..receipt()
            },
        );
        assert!(r.pending.is_none());
        assert_eq!(a.session_api_calls, 1);
    }
}
