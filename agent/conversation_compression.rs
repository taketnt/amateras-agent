//! One admission decision per model request. No provider is selected here.
use super::compaction::{
    conversation_compression_deadline::monotonic_seconds,
    guard::Trigger,
    session::{CompactionReport, CompactionSession, EngineAdapter},
};
use crate::{persistence::sqlite::conversation::sessions::Store, Agent};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Compression<'a> {
    pub session: &'a mut CompactionSession,
    pub engine: &'a mut dyn EngineAdapter,
}

impl Compression<'_> {
    pub fn compress_context(
        &mut self,
        agent: &mut Agent,
        focus: Option<&str>,
    ) -> Result<Option<CompactionReport>, String> {
        self.apply(agent, None, Trigger::Manual, None, focus)
    }
    pub(crate) fn apply(
        &mut self,
        agent: &mut Agent,
        store: Option<&mut Store>,
        trigger: Trigger,
        overflow: Option<&str>,
        focus: Option<&str>,
    ) -> Result<Option<CompactionReport>, String> {
        self.apply_checked(agent, store, trigger, overflow, focus, None)
    }
    fn apply_checked(
        &mut self,
        agent: &mut Agent,
        mut store: Option<&mut Store>,
        trigger: Trigger,
        overflow: Option<&str>,
        focus: Option<&str>,
        payload: Option<super::turn_overflow::PayloadLimit>,
    ) -> Result<Option<CompactionReport>, String> {
        let now = monotonic_seconds();
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs_f64();
        let history = agent.history();
        let tokens = self.engine.count_tokens(history);
        if trigger != Trigger::Manual
            && (!self.session.policy.enabled
                || (overflow.is_none() && tokens < self.session.policy.threshold))
        {
            return Ok(None);
        }
        let mut next = self.session.clone();
        if let Some(db) = store.as_deref_mut() {
            db.refresh_guard(&mut next.guard_snapshot, now, wall)?;
        }
        let estimate = i64::try_from(tokens).unwrap_or(i64::MAX);
        let decision = match overflow {
            Some(err) => next.on_overflow(err, estimate, now, wall).1,
            None if trigger == Trigger::Manual => next.manual_check(history.len()),
            None => next.before_request_for(estimate, now, wall, trigger),
        };
        if decision.new_recovery_deadline.is_some() || decision.new_ineffective_count.is_some() {
            if let Some(db) = store.as_deref() {
                db.persist_guard_decision(&next.guard_snapshot)?;
            }
        }
        if !decision.allow {
            *self.session = next;
            return Ok(None);
        }
        let mut run = || {
            let mut report = next.run(history, trigger, self.engine, now, wall, focus);
            // A failed model request can be resumed from the stored input. Never
            // replace its original user row with a merged or synthetic request.
            let ineffective =
                payload.is_some_and(|limit| !limit.improved(history, &report.messages));
            if report.changed()
                && (ineffective
                    || report.messages.is_empty()
                    || history.last().is_some_and(|m| m["role"] == "user")
                        && report.messages.last() != history.last())
            {
                next.compaction_count = self.session.compaction_count;
                next.last_prompt_tokens = tokens;
                next.guard_snapshot = self.session.guard_snapshot;
                report.messages = history.to_vec();
                report.after_rows = history.len();
                report.after_tokens = report.before_tokens;
                report.outcome = super::compaction::session::CompactionOutcome::Aborted;
                report.error = Some(
                    if ineffective {
                        "compaction did not reduce payload size"
                    } else {
                        "compaction would replace the active request"
                    }
                    .into(),
                );
            }
            report
        };
        let report = if let Some(db) = store {
            let Some(report) = db.compact(history, run)? else {
                return Ok(None);
            };
            report
        } else {
            run()
        };
        if report.changed() {
            agent.history = report.messages.clone();
        }
        *self.session = next;
        Ok(Some(report))
    }
}

pub(crate) fn model_request(
    agent: &mut Agent,
    provider: &mut impl crate::Provider,
    mut store: Option<&mut Store>,
    runtime: &mut Compression<'_>,
    budget: usize,
    recovery: &super::turn_truncation::LengthRecovery,
    retry: (
        &super::turn_empty_response::EmptyTurn,
        &mut super::turn_recovery::RetryPatch,
    ),
) -> Result<(super::turn_api_error::Attempt, usize), String> {
    use super::compaction::policy::stated_window;
    let mut calls = 0;
    let mut overflow = None;
    loop {
        let trigger = if overflow.is_some() {
            Trigger::Overflow
        } else if agent.history().last().is_some_and(|m| m["role"] == "tool") {
            Trigger::PostTool
        } else {
            Trigger::PreApi
        };
        let result = runtime.apply(
            agent,
            store.as_deref_mut(),
            trigger,
            overflow.as_deref(),
            None,
        )?;
        if let Some(previous) = overflow.take() {
            if !result.as_ref().is_some_and(CompactionReport::changed) {
                return Err(previous);
            }
        }
        if runtime.session.policy.abort_on_failure {
            if let Some(err) = result.and_then(|r| r.error) {
                return Err(err);
            }
        }
        calls += 1;
        match recovery.request(agent, provider, retry.0, retry.1) {
            Ok(reply) => return Ok((reply, calls)),
            Err(error)
                if calls < budget
                    && calls <= runtime.session.policy.max_attempts
                    && stated_window(&error).is_some() =>
            {
                overflow = Some(error)
            }
            Err(error) => return Err(error),
        }
    }
}

/// A structured failure contributes a normalized window, never provider
/// text. Only retry when the compressor actually changed the transcript.
pub(crate) fn recover_provider_window(
    runtime: Option<&mut Compression<'_>>,
    agent: &mut Agent,
    store: Option<&mut Store>,
    window: Option<usize>,
    payload: Option<super::turn_overflow::PayloadLimit>,
    attempts: &mut usize,
) -> Result<bool, String> {
    let Some(runtime) = runtime else {
        return Ok(false);
    };
    if *attempts >= runtime.session.policy.max_attempts || !runtime.session.policy.enabled {
        return Ok(false);
    }
    *attempts += 1;
    let hint = window
        .map(|n| format!("maximum context length is {n} tokens"))
        .unwrap_or_else(|| "payload too large".into());
    Ok(runtime
        .apply_checked(agent, store, Trigger::Overflow, Some(&hint), None, payload)?
        .as_ref()
        .is_some_and(CompactionReport::changed))
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct CommitOutcome {
        compressed: Vec<serde_json::Value>,
        commit_started_at: f64,
        split_status: String => "not_applicable",
        session_commit_succeeded: bool => false,
        compacted_in_place: bool => false,
        made_progress: bool => false,
        rolled_back: bool => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct SummaryPhase {
        messages: Vec<serde_json::Value>,
        compressed: serde_json::Value => null,
        messages_before_compression: Option<Vec<serde_json::Value>> => null,
        approx_tokens: Option<i64> => null,
        pre_msg_count: i64 => 0,
        abort_prompt: Option<String> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Attempt {
        snapshot: serde_json::Map<String, serde_json::Value>,
        generation: i64,
        started_at: f64,
        seed: std::collections::BTreeMap<String, serde_json::Value>,
        durable_cooldown_authoritative: Option<bool> => null,
        durable_cooldown_state: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
        selected_in_place: bool => false,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompressionProgress {
    Start,
    Heartbeat,
    Done,
    PreApi {
        tokens: u64,
    },
    Preflight {
        tokens: u64,
        threshold: u64,
    },
    Idle {
        seconds: u64,
        tokens: u64,
    },
    TooLarge {
        tokens: u64,
        attempt: usize,
        cap: usize,
    },
    Messages {
        before: usize,
        after: usize,
    },
    Tokens {
        before: u64,
        after: u64,
    },
    Reduced {
        old: u64,
        new: u64,
    },
}
impl CompressionProgress {
    pub fn render(self) -> String {
        use super::compaction::{
            conversation_compression_lease::{
                COMPACTION_HEARTBEAT_STATUS, COMPACTION_STATUS_MARKER,
            },
            ui::display::commas,
        };
        match self{
 Self::Start=>format!("🗜️ {COMPACTION_STATUS_MARKER} — summarizing earlier conversation so I can continue..."),
 Self::Heartbeat=>COMPACTION_HEARTBEAT_STATUS.into(),
 Self::Done=>"✓ Context compaction complete — continuing turn...".into(),
 Self::PreApi{tokens}=>format!("📦 Pre-API compression: ~{} tokens near the context/output limit. Compacting before the next model call.",commas(tokens)),
 Self::Preflight{tokens,threshold}=>format!("📦 Preflight compression: ~{} tokens >= {} threshold. This may take a moment.",commas(tokens),commas(threshold)),
 Self::Idle{seconds,tokens}=>format!("💤 Resumed after {seconds}s idle — compacting ~{} tokens before continuing.",commas(tokens)),
 Self::TooLarge{tokens,attempt,cap}=>format!("🗜️ Context too large (~{} tokens) — compressing ({attempt}/{cap})...",commas(tokens)),
 Self::Messages{before,after}=>format!("🗜️ Compressed {before} → {after} messages, retrying..."),
 Self::Tokens{before,after}=>format!("🗜️ Compressed ~{} → ~{} tokens, retrying...",commas(before),commas(after)),
 Self::Reduced{old,new}=>format!("🗜️ Context reduced to {} tokens (was {}), retrying...",commas(new),commas(old)),
 }
    }
}

pub const SPLIT_FAILURE_COOLDOWN_SECONDS: usize = 60;

crate::native::inputs::fields! {
    @module runtime_inputs;
    TodoMessage {
        content,
        role,
        todo_snapshot_synthetic ["_todo_snapshot_synthetic"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    CompressKwargs {
        memory_context ["memory_context"],
    }
}
