//! Persistence boundaries for the local, synchronous agent.
use crate::session_rules::tool_result_order::replay;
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

pub struct Session {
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
        Ok(Self { store, agent })
    }
    pub fn approvals_mut(&mut self) -> &mut crate::approval::gate::Gate {
        &mut self.agent.approvals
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
        json!({"phase":self.store.phase,"eligible":self.store.phase=="results"&&v.eligible(),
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
        super::conversation_loop::run_with_compaction(
            &mut self.agent,
            prompt,
            provider,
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
        self.store.flush(&self.agent, "following")?;
        let mut msg = super::turn_response_intake::normalize_model_response(
            provider.answer_only(&replay(self.agent.history()))?,
        );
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
        let answer = super::think_scrubber::strip_think_blocks(
            msg["content"].as_str().ok_or("empty final answer")?,
        )
        .trim()
        .to_owned();
        if answer.is_empty() {
            return Err("empty final answer".into());
        }
        msg["content"] = answer.clone().into();
        self.agent.history.push(msg);
        self.store.flush(&self.agent, "complete")?;
        Ok(answer)
    }
}
