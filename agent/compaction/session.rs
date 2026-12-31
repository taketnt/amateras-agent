//! Per-session admission and outcome accounting. Durable guard snapshots
//! are supplied by the host. No session store is opened by a compaction pass.
pub use super::_engine_bindings::{
    context_engine_persistence, finalize_context_engine_compression_notification, SessionBinding,
};
use super::{
    guard::{evaluate_local, GuardDecision, GuardSnapshot, Trigger, TriggerClass},
    policy::{compute_tail_budget, compute_threshold, stated_window, CompactionPolicy},
};
use crate::agent::context_engine::contract::ContextEngine;
use serde_json::{json, Value};

pub const SUMMARY_FAILURE_COOLDOWN_SECONDS: f64 = 600.;
pub const MANUAL_MIN_MESSAGES: usize = 4;
pub type Messages = Vec<Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactionOutcome {
    Compacted,
    Fallback,
    Aborted,
    Grew,
    Nothing,
}

impl CompactionOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compacted => "compacted",
            Self::Fallback => "fallback",
            Self::Aborted => "aborted",
            Self::Grew => "grew",
            Self::Nothing => "nothing",
        }
    }

    fn changed(self) -> bool {
        matches!(self, Self::Compacted | Self::Fallback)
    }
}

#[derive(Clone)]
pub struct CompactionReport {
    pub outcome: CompactionOutcome,
    pub before_tokens: usize,
    pub after_tokens: usize,
    pub before_rows: usize,
    pub after_rows: usize,
    pub error: Option<String>,
    pub messages: Messages,
}

impl CompactionReport {
    pub fn changed(&self) -> bool {
        self.outcome.changed()
    }
}

// Do not include conversation content in diagnostics or report equality.
impl std::fmt::Debug for CompactionReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompactionReport")
            .field("outcome", &self.outcome)
            .field("before_tokens", &self.before_tokens)
            .field("after_tokens", &self.after_tokens)
            .field("before_rows", &self.before_rows)
            .field("after_rows", &self.after_rows)
            .field("error", &self.error)
            .finish()
    }
}

impl PartialEq for CompactionReport {
    fn eq(&self, other: &Self) -> bool {
        self.outcome == other.outcome
            && self.before_tokens == other.before_tokens
            && self.after_tokens == other.after_tokens
            && self.before_rows == other.before_rows
            && self.after_rows == other.after_rows
            && self.error == other.error
    }
}
impl Eq for CompactionReport {}

#[derive(Clone, Debug, Default)]
pub struct EngineResult {
    pub messages: Messages,
    pub fallback_used: bool,
    pub aborted: bool,
}

pub trait EngineAdapter {
    fn count_tokens(&self, messages: &[Value]) -> usize;
    fn compact(
        &mut self,
        messages: Messages,
        current_tokens: usize,
        focus: Option<&str>,
        force: bool,
        bypass_cooldown: bool,
    ) -> Result<EngineResult, String>;
}

/// Plugin entry point. The stock compressor can override compress_for_session
/// to report its abort/fallback flags and honor the overflow-only bypass.
pub trait SessionEngine: ContextEngine {
    fn compress(
        &mut self,
        messages: Messages,
        current_tokens: usize,
        focus: Option<&str>,
        force: bool,
    ) -> Result<Messages, String>;

    fn compress_for_session(
        &mut self,
        messages: Messages,
        current_tokens: usize,
        focus: Option<&str>,
        force: bool,
        _bypass_cooldown: bool,
    ) -> Result<EngineResult, String> {
        let messages = self.compress(messages, current_tokens, focus, force)?;
        Ok(EngineResult {
            messages,
            ..Default::default()
        })
    }
}

type Counter<'a> = dyn Fn(&[Value]) -> usize + 'a;

pub struct ContextEngineAdapter<'a> {
    pub engine: &'a mut dyn SessionEngine,
    count: Box<Counter<'a>>,
}
impl<'a> ContextEngineAdapter<'a> {
    pub fn new(engine: &'a mut dyn SessionEngine) -> Self {
        Self::with_counter(engine, |rows| {
            rough_tokens(rows, super::context_accounting::current_image_token_cost())
        })
    }

    pub fn with_counter(
        engine: &'a mut dyn SessionEngine,
        count: impl Fn(&[Value]) -> usize + 'a,
    ) -> Self {
        Self {
            engine,
            count: Box::new(count),
        }
    }
}

impl EngineAdapter for ContextEngineAdapter<'_> {
    fn count_tokens(&self, messages: &[Value]) -> usize {
        (self.count)(messages)
    }

    fn compact(
        &mut self,
        messages: Messages,
        current_tokens: usize,
        focus: Option<&str>,
        force: bool,
        bypass_cooldown: bool,
    ) -> Result<EngineResult, String> {
        self.engine
            .compress_for_session(messages, current_tokens, focus, force, bypass_cooldown)
    }
}

/// Standalone estimate for uncalibrated routes. A host with provider-specific
/// audio and reasoning accounting supplies its own counter via with_counter.
pub(crate) fn rough_tokens(messages: &[Value], image_cost: usize) -> usize {
    fn image(part: &Value) -> bool {
        matches!(
            part["type"].as_str(),
            Some("image" | "image_url" | "input_image" | "output_image")
        )
    }
    messages
        .iter()
        .map(|row| {
            let mut images = 0usize;
            let mut shadow = serde_json::Map::new();
            let sidecar = row["api_content"].as_str().filter(|text| {
                !text.is_empty()
                    && matches!(row["role"].as_str(), Some("user" | "assistant"))
                    && !row["content"].is_array()
            });
            for (key, value) in row.as_object().into_iter().flatten() {
                let content = match key.as_str() {
                    "api_content" | "display_metadata" | "timestamp" | "_row_id"
                    | "_tool_call_uid" | "_tool_call_uids" | "message_id" => continue,
                    "reasoning"
                        if row["reasoning_content"]
                            .as_str()
                            .is_some_and(|s| !s.trim().is_empty()) =>
                    {
                        continue
                    }
                    "encrypted_content" => json!(""),
                    "content" if sidecar.is_some() => continue,
                    "content" if value["_multimodal"] == true => {
                        images += value["content"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|v| image(v))
                            .count();
                        json!(value["text_summary"].as_str().unwrap_or_default())
                    }
                    "content"
                    | "output"
                    | "_anthropic_content_blocks"
                    | "codex_reasoning_items"
                        if value.is_array() =>
                    {
                        Value::Array(
                            value
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|item| {
                                    if image(item) {
                                        images += 1;
                                        json!({"type":item["type"],"image":"[stripped]"})
                                    } else if matches!(
                                        item["type"].as_str(),
                                        Some("input_audio" | "audio")
                                    ) {
                                        json!({"type":item["type"],"audio":"[stripped]"})
                                    } else if item.get("encrypted_content").is_some() {
                                        let mut stripped = item.clone();
                                        stripped["encrypted_content"] = json!("");
                                        stripped
                                    } else {
                                        item.clone()
                                    }
                                })
                                .collect(),
                        )
                    }
                    _ => value.clone(),
                };
                shadow.insert(key.clone(), content);
            }
            if let Some(text) = sidecar {
                shadow.insert("content".into(), json!(text));
            }
            let text = Value::Object(shadow).to_string();
            let mut bytes = 0usize;
            let mut dense = 0usize;
            for ch in text.chars() {
                if matches!(ch as u32, 0x1100..=0x11ff | 0x2e80..=0x9fff | 0xa960..=0xa97f
                | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff00..=0xffef)
                {
                    dense += 1;
                } else {
                    bytes += ch.len_utf8();
                }
            }
            images
                .saturating_mul(image_cost)
                .saturating_add(dense + bytes.div_ceil(4))
        })
        .fold(0, usize::saturating_add)
}

fn clamp_policy(policy: CompactionPolicy, stated: usize) -> CompactionPolicy {
    if stated >= policy.context_length {
        return policy;
    }
    let reserve = policy.context_length.saturating_sub(policy.input_window);
    let effective = if stated > reserve {
        stated - reserve
    } else {
        stated
    };
    let ratio = if policy.input_window > 0 {
        policy.threshold as f64 / policy.input_window as f64
    } else {
        0.5
    };
    let threshold = policy.threshold.min(compute_threshold(effective, ratio));
    CompactionPolicy {
        context_length: stated,
        input_window: effective,
        threshold,
        tail_budget: compute_tail_budget(stated, threshold),
        ..policy
    }
}

fn denied(reason: &str) -> GuardDecision {
    GuardDecision {
        reason: Some(reason.into()),
        ..Default::default()
    }
}

#[derive(Debug, Clone)]
pub struct CompactionSession {
    initial_policy: CompactionPolicy,
    pub policy: CompactionPolicy,
    pub in_place: bool,
    pub guard_snapshot: GuardSnapshot,
    pub last_prompt_tokens: usize,
    pub compaction_count: usize,
}

impl CompactionSession {
    pub fn new(policy: CompactionPolicy) -> Self {
        Self {
            initial_policy: policy,
            policy,
            in_place: true,
            guard_snapshot: GuardSnapshot::default(),
            last_prompt_tokens: 0,
            compaction_count: 0,
        }
    }

    pub fn evaluate_guard(
        &mut self,
        trigger: Trigger,
        now_monotonic: f64,
        now_wall: f64,
    ) -> GuardDecision {
        let decision = evaluate_local(
            &self.guard_snapshot,
            now_monotonic,
            now_wall,
            trigger.class() == TriggerClass::Overflow,
        );
        if let Some(deadline) = decision.new_recovery_deadline {
            self.guard_snapshot.anti_thrash_recovery_deadline = deadline;
        }
        if let Some(count) = decision.new_ineffective_count {
            self.guard_snapshot.ineffective_count = count;
        }
        decision
    }

    pub fn before_request(
        &mut self,
        request_tokens: i64,
        now_monotonic: f64,
        now_wall: f64,
    ) -> GuardDecision {
        self.before_request_for(request_tokens, now_monotonic, now_wall, Trigger::PreApi)
    }

    pub fn before_request_for(
        &mut self,
        request_tokens: i64,
        now_monotonic: f64,
        now_wall: f64,
        trigger: Trigger,
    ) -> GuardDecision {
        self.last_prompt_tokens = usize::try_from(request_tokens.max(0)).unwrap_or(usize::MAX);
        if !self.policy.enabled {
            return denied("disabled");
        }
        if request_tokens < 0 || self.last_prompt_tokens < self.policy.threshold {
            return denied("below_threshold");
        }
        self.evaluate_guard(trigger, now_monotonic, now_wall)
    }

    pub fn on_overflow(
        &mut self,
        error: &str,
        request_tokens: i64,
        now_monotonic: f64,
        now_wall: f64,
    ) -> (CompactionPolicy, GuardDecision) {
        self.last_prompt_tokens = usize::try_from(request_tokens.max(0)).unwrap_or(usize::MAX);
        if let Some(stated) = stated_window(error) {
            self.policy = clamp_policy(self.policy, stated);
        }
        let decision = if self.policy.enabled {
            self.evaluate_guard(Trigger::Overflow, now_monotonic, now_wall)
        } else {
            denied("disabled")
        };
        (self.policy, decision)
    }

    fn cleared(&self) -> GuardSnapshot {
        GuardSnapshot {
            anti_thrash_recovery_seconds: self.guard_snapshot.anti_thrash_recovery_seconds,
            ..Default::default()
        }
    }

    pub fn manual_check(&mut self, message_count: usize) -> GuardDecision {
        self.manual_check_with_minimum(message_count, MANUAL_MIN_MESSAGES)
    }

    pub fn manual_check_with_minimum(
        &mut self,
        message_count: usize,
        minimum: usize,
    ) -> GuardDecision {
        self.guard_snapshot = self.cleared();
        if message_count < minimum {
            return denied("too_few_messages");
        }
        GuardDecision {
            allow: true,
            ..Default::default()
        }
    }

    pub fn run(
        &mut self,
        messages: &[Value],
        trigger: Trigger,
        engine: &mut dyn EngineAdapter,
        now_monotonic: f64,
        _now_wall: f64,
        focus: Option<&str>,
    ) -> CompactionReport {
        use CompactionOutcome::*;
        let before_tokens = engine.count_tokens(messages);
        let class = trigger.class();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            engine.compact(
                messages.to_vec(),
                before_tokens,
                focus,
                class == TriggerClass::Manual,
                class == TriggerClass::Overflow,
            )
        }))
        .unwrap_or_else(|_| Err("compaction engine panicked".into()));
        let (outcome, kept, after_tokens, error) = match result {
            Err(error) => (Aborted, messages.to_vec(), before_tokens, Some(error)),
            Ok(result) => {
                let after = engine.count_tokens(&result.messages);
                let outcome = if result.aborted {
                    Aborted
                } else if after > before_tokens {
                    Grew
                } else if after == before_tokens {
                    Nothing
                } else if result.fallback_used {
                    Fallback
                } else {
                    Compacted
                };
                if outcome.changed() {
                    (outcome, result.messages, after, None)
                } else {
                    (outcome, messages.to_vec(), before_tokens, None)
                }
            }
        };
        match outcome {
            Compacted | Fallback => {
                self.guard_snapshot = self.cleared();
                self.compaction_count = self.compaction_count.saturating_add(1);
                self.last_prompt_tokens = after_tokens;
            }
            Aborted => {}
            Grew | Nothing => {
                self.guard_snapshot.ineffective_count =
                    self.guard_snapshot.ineffective_count.saturating_add(1);
            }
        }
        if matches!(outcome, Aborted | Fallback) {
            self.guard_snapshot.summary_failure_cooldown_until =
                now_monotonic + SUMMARY_FAILURE_COOLDOWN_SECONDS;
        }
        CompactionReport {
            outcome,
            error,
            before_tokens,
            after_tokens,
            before_rows: messages.len(),
            after_rows: kept.len(),
            messages: kept,
        }
    }

    pub fn rebase(&mut self, policy: CompactionPolicy) {
        if policy != self.initial_policy {
            self.initial_policy = policy;
            self.policy = policy;
        }
    }

    pub fn reset(&mut self) {
        *self = Self {
            in_place: self.in_place,
            ..Self::new(self.initial_policy)
        };
    }
}

crate::native::records::labels! {
    CompactionOutcome {
        Compacted => "compacted",
        Fallback => "fallback",
        Aborted => "aborted",
        Grew => "grew",
        Nothing => "nothing",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> CompactionPolicy {
        CompactionPolicy {
            enabled: true,
            context_length: 128_000,
            input_window: 120_000,
            threshold: 90_000,
            ..Default::default()
        }
    }

    #[test]
    fn enabled_threshold_and_manual_reset_are_independent() {
        let mut session = CompactionSession::new(policy());
        assert_eq!(
            session.before_request(-1, 0., 0.).reason.as_deref(),
            Some("below_threshold")
        );
        assert_eq!(session.last_prompt_tokens, 0);
        assert!(session.before_request(90_000, 0., 0.).allow);
        session.policy.enabled = false;
        assert_eq!(
            session.before_request(100_000, 0., 0.).reason.as_deref(),
            Some("disabled")
        );
        assert!(
            !session
                .on_overflow("maximum context length is 65536", 100_000, 0., 0.)
                .1
                .allow
        );
        session.guard_snapshot.anti_thrash_recovery_seconds = 15.;
        session.guard_snapshot.ineffective_count = 4;
        assert_eq!(
            session.manual_check(3).reason.as_deref(),
            Some("too_few_messages")
        );
        assert_eq!(session.guard_snapshot.ineffective_count, 0);
        assert_eq!(session.guard_snapshot.anti_thrash_recovery_seconds, 15.);
        assert!(session.manual_check(4).allow);
    }

    #[test]
    fn overflow_keeps_reserve_and_never_enlarges_the_window() {
        let initial = policy();
        let mut session = CompactionSession::new(initial);
        session.guard_snapshot.summary_failure_cooldown_until = 20.;
        session.guard_snapshot.refill_tripped = true;
        assert!(!session.before_request(100_000, 1., 1.).allow);
        let (clamped, decision) =
            session.on_overflow("maximum context length is 65536", 100_000, 1., 1.);
        assert!(decision.allow);
        assert_eq!(clamped.input_window, 57_536);
        assert_eq!(clamped.threshold, compute_threshold(57_536, 0.75));
        assert_eq!(
            clamped.tail_budget,
            compute_tail_budget(65_536, clamped.threshold)
        );
        session.rebase(initial);
        assert_eq!(session.policy, clamped);
        session.on_overflow("maximum context length is 128000", 100_000, 1., 1.);
        assert_eq!(session.policy, clamped);
        session.on_overflow("supports only up to 4096", 10_000, 1., 1.);
        assert_eq!(session.policy.input_window, 4096);
        session.in_place = false;
        session.reset();
        assert_eq!(session.policy, initial);
        assert!(!session.in_place);
        assert!(!session.guard_snapshot.refill_tripped);
    }

    struct Mock(CompactionOutcome);
    impl EngineAdapter for Mock {
        fn count_tokens(&self, rows: &[Value]) -> usize {
            rows.len()
        }
        fn compact(
            &mut self,
            mut rows: Messages,
            current: usize,
            focus: Option<&str>,
            force: bool,
            bypass: bool,
        ) -> Result<EngineResult, String> {
            if current != 2 || focus != Some("topic") || force || !bypass {
                return Err("incorrect routing".into());
            }
            rows[0]["content"] = json!("changed");
            match self.0 {
                CompactionOutcome::Nothing => {}
                CompactionOutcome::Grew => rows.push(json!({})),
                _ => {
                    rows.pop();
                }
            }
            Ok(EngineResult {
                messages: rows,
                fallback_used: self.0 == CompactionOutcome::Fallback,
                aborted: self.0 == CompactionOutcome::Aborted,
            })
        }
    }

    #[test]
    fn only_real_reductions_replace_the_transcript() {
        use CompactionOutcome::*;
        let original = vec![json!({"content":"original"}), json!({})];
        for outcome in [Compacted, Fallback, Aborted, Nothing, Grew] {
            let mut session = CompactionSession::new(policy());
            session.guard_snapshot.ineffective_count = 1;
            let report = session.run(
                &original,
                Trigger::Overflow,
                &mut Mock(outcome),
                2.,
                5.,
                Some("topic"),
            );
            assert_eq!(report.outcome, outcome);
            assert_eq!(report.before_tokens, 2);
            assert_eq!(report.after_tokens, if report.changed() { 1 } else { 2 });
            if report.changed() {
                assert_eq!(report.messages[0]["content"], "changed");
                assert_eq!(session.compaction_count, 1);
                assert_eq!(session.last_prompt_tokens, 1);
                assert_eq!(session.guard_snapshot.ineffective_count, 0);
            } else {
                assert_eq!(report.messages, original);
                assert_eq!(session.compaction_count, 0);
                assert_eq!(
                    session.guard_snapshot.ineffective_count,
                    if outcome == Aborted { 1 } else { 2 }
                );
            }
            let cooldown = if matches!(outcome, Fallback | Aborted) {
                602.
            } else {
                0.
            };
            assert_eq!(
                session.guard_snapshot.summary_failure_cooldown_until,
                cooldown
            );
        }
    }

    #[test]
    fn rebase_preserves_the_probe_window() {
        let mut session = CompactionSession::new(policy());
        session.guard_snapshot.ineffective_count = 2;
        assert!(!session.evaluate_guard(Trigger::PreApi, 1., 50.).allow);
        assert_eq!(session.guard_snapshot.anti_thrash_recovery_deadline, 650.);
        let new_policy = CompactionPolicy {
            threshold: 80_000,
            ..policy()
        };
        session.rebase(new_policy);
        assert!(
            session
                .evaluate_guard(Trigger::PreApi, 5., 650.)
                .probe_released
        );
        assert_eq!(session.guard_snapshot.ineffective_count, 1);
        assert_eq!(session.guard_snapshot.anti_thrash_recovery_deadline, 0.);
        session.reset();
        assert_eq!(session.policy, new_policy);
    }

    struct Plugin;
    impl ContextEngine for Plugin {}
    impl SessionEngine for Plugin {
        fn compress(
            &mut self,
            mut messages: Messages,
            _: usize,
            _: Option<&str>,
            force: bool,
        ) -> Result<Messages, String> {
            messages.clear();
            if !force {
                return Err("forced only".into());
            }
            Ok(messages)
        }
    }

    #[test]
    fn plugin_failure_preserves_rows_and_manual_pass_forces_compression() {
        let mut plugin = Plugin;
        let mut adapter = ContextEngineAdapter::with_counter(&mut plugin, |rows| rows.len() * 8);
        let mut session = CompactionSession::new(policy());
        let original = vec![json!({"content":"private"})];
        let failed = session.run(&original, Trigger::PreApi, &mut adapter, 10., 0., None);
        assert_eq!(failed.error.as_deref(), Some("forced only"));
        assert_eq!(failed.messages, original);
        assert_eq!(session.guard_snapshot.summary_failure_cooldown_until, 610.);
        assert!(!format!("{failed:?}").contains("private"));
        let changed = session.run(&original, Trigger::Manual, &mut adapter, 11., 0., None);
        assert!(changed.changed());
        assert_eq!(changed.before_tokens, 8);
        assert_eq!(changed.after_tokens, 0);
        assert_eq!(session.guard_snapshot.summary_failure_cooldown_until, 0.);
    }

    #[test]
    fn rough_estimate_prices_media_once_and_prefers_wire_text() {
        let msg =
            |data: &str| json!({"role":"user","content":[{"type":"image_url","image_url":data}]});
        let image = rough_tokens(&[msg("a")], 1500);
        assert_eq!(image, rough_tokens(&[msg(&"a".repeat(4000))], 1500));
        assert!(image >= 1500);
        let wire = json!({"role":"assistant","content":"短"});
        let display = json!({"role":"assistant","content":"long".repeat(2000),"api_content":"短"});
        assert_eq!(rough_tokens(&[wire], 0), rough_tokens(&[display], 0));
    }
}
