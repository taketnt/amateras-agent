//! Persistence boundaries for the local, synchronous agent.
use crate::{
    persistence::sqlite::conversation::sessions::Store,
    session_rules::{
        display_kinds::is_machinery,
        safe_continuation::{evaluate_safe_continuation, Fences, Verdict},
    },
    Agent, Provider,
};
use serde_json::{json, Value};
use std::path::Path;

use super::agent_runtime_helpers::{
    HealMonitor, HealStats, InFlightTurns, RepairScope, TurnRegistration,
};
use std::sync::LazyLock;

static ACTIVE: LazyLock<InFlightTurns> = LazyLock::new(InFlightTurns::default);
static REPAIRS: LazyLock<HealMonitor> = LazyLock::new(HealMonitor::default);

/// Session IDs need only be unique within one database. Keep paths and
/// session names out of diagnostic messages and in-memory counter keys.
fn diagnostic_key(path: &Path, id: &str) -> String {
    use sha2::{Digest, Sha256};
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut digest = Sha256::new();
    digest.update(path.as_os_str().as_encoded_bytes());
    digest.update([0]);
    digest.update(id.as_bytes());
    format!("{:x}", digest.finalize())
}

struct SessionTurn<'a, P: Provider> {
    provider: &'a mut P,
    previous: Option<RepairScope>,
    _registration: TurnRegistration,
}

impl<'a, P: Provider> SessionTurn<'a, P> {
    fn begin(provider: &'a mut P, key: &str) -> Self {
        let mut registration = ACTIVE.note_turn_start(key);
        if let Some(warning) = registration.overlap.take() {
            provider.session_warning(warning);
        }
        let previous = provider
            .repair_scope_mut()
            .map(|scope| std::mem::replace(scope, RepairScope::new(REPAIRS.clone(), key)));
        Self {
            provider,
            previous,
            _registration: registration,
        }
    }
}

impl<P: Provider> Drop for SessionTurn<'_, P> {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            if let Some(scope) = self.provider.repair_scope_mut() {
                *scope = previous;
            }
        }
    }
}

pub struct Session {
    diagnostic_key: String,
    store: Store,
    agent: Agent,
}
impl Session {
    pub fn open(path: &Path, id: &str, create: bool) -> Result<Self, String> {
        Self::open_with_limit(path, id, create, 10_000)
    }
    pub fn open_with_limit(
        path: &Path,
        id: &str,
        create: bool,
        limit: usize,
    ) -> Result<Self, String> {
        if limit == 0 {
            return Err("expected a positive resume message limit".into());
        }
        let (store, agent) = Store::open(path, id, create, limit)?;
        Ok(Self {
            store,
            agent,
            diagnostic_key: diagnostic_key(path, id),
        })
    }
    pub fn sanitizer_heal_stats(&self) -> Option<HealStats> {
        REPAIRS.get_sanitizer_heal_stats(&self.diagnostic_key)
    }
    pub fn approvals_mut(&mut self) -> &mut crate::approval::gate::Gate {
        &mut self.agent.approvals
    }
    pub fn set_registered_tools(
        &mut self,
        tools: Option<super::turn_tool_round::RegisteredTools>,
    ) -> Result<(), String> {
        if tools
            .as_ref()
            .is_some_and(|r| r.session() != self.store.session_id())
        {
            return Err("tool scope belongs to another session".into());
        }
        self.agent.set_registered_tools(tools);
        Ok(())
    }
    /// Apply the current profile after opening or resuming a session.
    pub fn set_reply_policy(&mut self, policy: super::redact_phone_policy::ReplyPolicy) {
        self.agent.set_reply_policy(policy);
    }
    pub fn set_result_policy(
        &mut self,
        policy: Option<crate::tools::results::ResultPolicy>,
    ) -> Result<(), String> {
        if policy
            .as_ref()
            .is_some_and(|p| p.session() != self.store.session_id())
        {
            return Err("result archive belongs to another session".into());
        }
        self.agent.set_result_policy(policy);
        Ok(())
    }
    pub fn agent(&self) -> &Agent {
        &self.agent
    }
    pub fn verdict(&self) -> Verdict<'_> {
        let history = self.agent.history();
        let start = history
            .iter()
            .rposition(|m| m["role"] == "user" && !is_machinery(m))
            .unwrap_or(history.len());
        // This backend has no background workers or pending approval queue.
        // An unrecognized phase must not imply an all-clear.
        let fences = match self.store.phase.as_str() {
            "new" | "input" | "calling" | "results" | "following" | "complete" | "stopped" => {
                Fences {
                    has_unverified_hold: Some(false),
                    user_stopped: Some(self.store.phase == "stopped"),
                    pending_wait: Some(false),
                    followup_started: Some(self.store.phase == "following"),
                }
            }
            _ => Fences::default(),
        };
        evaluate_safe_continuation(&history[start..], fences)
    }
    pub fn status(&self) -> Value {
        let v = self.verdict();
        json!({"phase":self.store.phase,"usage":self.agent.usage.snapshot(),"eligible":self.store.phase=="results"&&v.eligible(),
            "reason":v.reason,"completed_tool_call_ids":v.completed_tool_call_ids,"rows":self.agent.history().len()})
    }
    pub(super) fn adopt_unanswered_turn(history: &[Value], prompt: &str) -> bool {
        history.last().is_some_and(|row| {
            row["role"] == "user" && !is_machinery(row) && row["content"] == prompt
        })
    }
    pub fn turn(
        &mut self,
        prompt: &str,
        provider: &mut impl Provider,
        budget: usize,
    ) -> Result<String, String> {
        self.turn_with_compaction(prompt, provider, budget, None)
    }
    pub fn compress_context(
        &mut self,
        runtime: &mut super::conversation_compression::Compression<'_>,
        focus: Option<&str>,
    ) -> Result<Option<super::compaction::session::CompactionReport>, String> {
        if self.store.phase != "complete" {
            return Err("manual compression requires a complete turn".into());
        }
        runtime.apply(
            &mut self.agent,
            Some(&mut self.store),
            super::compaction::guard::Trigger::Manual,
            None,
            focus,
        )
    }
    pub fn turn_with_compaction(
        &mut self,
        prompt: &str,
        provider: &mut impl Provider,
        budget: usize,
        compression: Option<&mut super::conversation_compression::Compression<'_>>,
    ) -> Result<String, String> {
        let can_start = match self.store.phase.as_str() {
            "new" | "complete" => true,
            "input" => Self::adopt_unanswered_turn(self.agent.history(), prompt),
            _ => false,
        };
        if !can_start {
            return Err("unresolved turn; check session status".into());
        }
        let turn = SessionTurn::begin(provider, &self.diagnostic_key);
        super::conversation_loop::run_with_compaction(
            &mut self.agent,
            prompt,
            turn.provider,
            budget,
            Some(&mut self.store),
            compression,
        )
    }
    /// Fence a paused turn without replaying it or interrupting an in-flight operation.
    pub fn stop(&mut self) -> Result<(), String> {
        match self.store.phase.as_str() {
            "input" | "results" => self.store.flush(&self.agent, "stopped"),
            "stopped" => Ok(()),
            _ => Err("only a paused turn can be stopped".into()),
        }
    }
    pub fn resume(&mut self, provider: &mut impl Provider) -> Result<String, String> {
        let v = self.verdict();
        if self.store.phase != "results" || !v.eligible() {
            return Err(format!("resume refused: {}", v.reason));
        }
        // Only after the original durable receipts have passed the continuation
        // checks can we repair the projection for an answer-only request.
        let history = crate::session_rules::turns::repair_message_sequence(
            &self.agent.model_history()?,
            true,
        );
        let turn = SessionTurn::begin(provider, &self.diagnostic_key);
        self.store.flush(&self.agent, "following")?;
        let started = std::time::Instant::now();
        let reply = turn.provider.answer_only_reply(&history)?;
        self.agent.usage.book(
            &reply.usage,
            started.elapsed().as_secs_f64(),
            Some(&mut self.store),
        )?;
        let mut msg = super::turn_response_intake::normalize_model_response(reply.message);
        if super::turn_response_check::reasoning_deadline_exceeded(&msg) {
            if let Some(mut partial) = super::turn_response_intake::expired_partial(&msg)? {
                self.agent.reply_policy.scrub_message(&mut partial);
                self.agent.history.push(partial);
            }
            self.store.flush(&self.agent, "stopped")?;
            turn.provider
                .session_warning(super::turn_response_intake::DEADLINE_NOTICE.to_owned());
            return Err(super::turn_response_check::REASONING_DEADLINE_EXCEEDED.into());
        }
        if msg["role"] != "assistant"
            || !msg["function_call"].is_null()
            || !(msg["tool_calls"].is_null()
                || msg["tool_calls"].as_array().is_some_and(Vec::is_empty))
            || matches!(
                msg["finish_reason"].as_str(),
                Some(
                    "interrupted"
                        | "error"
                        | "error_finish"
                        | "content_filter"
                        | "length"
                        | "incomplete"
                )
            )
            || msg["display_metadata"]["interrupted"] == true
            || !msg["display_kind"].is_null()
        {
            return Err("expected a final answer without tool calls".into());
        }
        let answer = self
            .agent
            .reply_policy
            .visible(msg["content"].as_str().ok_or("empty final answer")?);
        if answer.is_empty() {
            return Err("empty final answer".into());
        }
        self.agent.usage.accept(&reply.usage);
        msg["content"] = answer.clone().into();
        self.agent.history.push(msg);
        self.store.flush(&self.agent, "complete")?;
        Ok(answer)
    }
}

crate::native::inputs::fields! {
    Msg {
        compressed_summary_has_user_turn ["_compressed_summary_has_user_turn"],
        content,
        display_kind,
        effect_disposition,
        finish_reason,
        message_id,
        name,
        observed,
        platform_message_id,
        projected_orphan ["_projected_orphan"],
        row_id ["_row_id"],
        timestamp,
        tool_call_id,
        tool_calls,
        tool_name,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        role,
        row_id ["_row_id"],
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    TipRow {
        ended_at,
    }
}

crate::native::inputs::required! {
    Msg {
        content,
    }
    Row {
        api_content,
        content,
        display_kind,
        display_metadata,
        effect_disposition,
        finish_reason,
        observed,
        platform_message_id,
        role,
        timestamp,
        tool_call_id,
        tool_calls,
        tool_name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Row {
        row_id ["_row_id"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Msg {
        platform_message_id_or_message_id ["platform_message_id", "message_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Msg {
        api_content,
        display_metadata || {},
    }
}

crate::native::inputs::assign! {
    Msg {
        set_display_kind ["display_kind"] => "hidden",
        set_display_metadata ["display_metadata"],
        set_platform_message_id ["platform_message_id"],
        set_row_id ["_row_id"],
        set_timestamp ["timestamp"],
    }
    Row {
        set_row_id ["_row_id"],
    }
}

crate::native::inputs::checks! {
    Msg {
        display_kind_is_null ["display_kind"] eq => null,
        role_is_assistant ["role"] eq => "assistant",
        role_is_tool ["role"] eq => "tool",
        role_is_user ["role"] eq => "user",
    }
    Row {
        role_is_assistant ["role"] eq => "assistant",
        role_is_tool ["role"] eq => "tool",
        row_id_is_null ["_row_id"] eq => null,
    }
}

#[cfg(test)]
mod session_diagnostic_tests {
    use super::*;
    use crate::native::stdio::{Stdio, StreamEvent};
    #[test]
    fn session_scope_is_restored_after_turn() {
        let private = HealMonitor::default();
        let mut p =
            Stdio::with_heal_monitor(json!({"session_id":"private"}), private.clone(), |_| {});
        {
            let turn = SessionTurn::begin(&mut p, "test:restore");
            turn.provider
                .repair_scope_mut()
                .unwrap()
                .observe(2, &Value::Null);
        }
        assert!(private.get_sanitizer_heal_stats("private").is_none());
        p.repair_scope_mut().unwrap().observe(1, &Value::Null);
        assert_eq!(
            private
                .get_sanitizer_heal_stats("private")
                .unwrap()
                .messages_healed,
            1
        );
        assert_eq!(
            REPAIRS
                .get_sanitizer_heal_stats("test:restore")
                .unwrap()
                .messages_healed,
            2
        );
    }
    #[test]
    fn overlapping_provider_notified_without_session_name() {
        let mut warnings = vec![];
        let mut first = Stdio;
        let mut second = Stdio::with_stream_events(|ev| warnings.push(ev));
        let outer = SessionTurn::begin(&mut first, "test:private-name");
        drop(SessionTurn::begin(&mut second, "test:private-name"));
        drop(outer);
        drop(SessionTurn::begin(&mut second, "test:private-name"));
        drop(second);
        assert_eq!(warnings.len(), 1);
        assert!(
            matches!(&warnings[0],StreamEvent::Warning(text) if !text.contains("private-name"))
        );
    }
    #[test]
    fn independent_databases_never_share_keys() {
        let path = Path::new("one.db");
        assert_ne!(
            diagnostic_key(path, "s"),
            diagnostic_key(Path::new("two.db"), "s")
        );
        assert_ne!(diagnostic_key(path, "s"), diagnostic_key(path, "t"));
    }
    #[test]
    fn unwind_releases_turn_and_provider_scope() {
        let mut p = Stdio::with_stream_events(|_| panic!("stale turn"));
        let scope = p.repair_scope_mut().unwrap().clone();
        scope.observe(1, &Value::Null);
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _turn = SessionTurn::begin(&mut p, "test:unwind");
            panic!("abort");
        }));
        assert!(failed.is_err());
        assert_eq!(
            p.repair_scope_mut().unwrap().stats().unwrap().heal_events,
            1
        );
        drop(SessionTurn::begin(&mut p, "test:unwind"));
    }
}
