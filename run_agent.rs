use crate::{agent::conversation_loop::run_conversation, tools::todo_tool::TodoStore, Provider};
use serde_json::Value;
#[derive(Default)]
pub struct Agent {
    pub plugin_notices: crate::agent::plugin_live_notes::Notices,
    pub pause_boundary: Option<crate::agent::estop::Boundary>,
    pub interrupts: std::sync::Arc<crate::agent::interrupt_control::InterruptControl>,
    pub usage: crate::agent::turn_usage::SessionUsage,
    pub turn_summary: crate::agent::turn_summary::TurnSummaryCollector,
    pub(crate) retry_receipts: crate::agent::turn_retry_receipt::TurnReceipts,
    pub(crate) last_retry_receipts: Vec<Value>,
    pub(crate) provider_failures: Vec<Value>,
    pub tool_tally: crate::agent::turn_tool_tally::ToolTally,
    pub guardrails: crate::agent::tool_guardrails::ToolCallGuardrailController,
    pub approvals: crate::approval::gate::Gate,
    pub todos: TodoStore,
    pub(crate) history: Vec<Value>,
    pub(crate) registered: Option<crate::agent::turn_tool_round::RegisteredTools>,
    pub(crate) result_policy: Option<crate::tools::results::ResultPolicy>,
}
impl Agent {
    pub(crate) fn check_paused(&self) -> Result<(), String> {
        if let Some(boundary) = &self.pause_boundary {
            return boundary.check();
        }
        Ok(())
    }
    /// Diagnostics for the last completed or stopped turn. No message text.
    pub fn retry_receipts(&self) -> &[Value] {
        &self.last_retry_receipts
    }
    /// Normalized failure decisions for the last turn, excluding provider text.
    pub fn provider_failures(&self) -> &[Value] {
        &self.provider_failures
    }
    /// Affects outgoing tool results only. Local recovery history is unchanged.
    pub fn set_result_policy(&mut self, policy: Option<crate::tools::results::ResultPolicy>) {
        self.result_policy = policy;
    }
    pub fn result_store(&self) -> Option<crate::tools::results::ResultStore<'_>> {
        self.result_policy.as_ref().map(|p| p.store())
    }
    pub fn model_history(&self) -> Result<std::borrow::Cow<'_, [Value]>, String> {
        let replay = crate::session_rules::tool_result_order::replay(self.history());
        match &self.result_policy {
            Some(policy) => policy
                .project_registered(&replay, self.registered.as_ref())
                .map(std::borrow::Cow::Owned)
                .map_err(|_| "tool result projection failed".to_owned()),
            None => Ok(replay),
        }
    }
    /// Replace the default local tool set with a host-selected session catalog.
    pub fn set_registered_tools(
        &mut self,
        tools: Option<crate::agent::turn_tool_round::RegisteredTools>,
    ) {
        self.registered = tools;
    }
    /// Discovery totals for the active or most recent turn.
    pub fn tool_search_usage(&self) -> Option<crate::tools::deferral::SearchUsage> {
        self.registered.as_ref()?.search_usage()
    }
    pub fn registered_definitions(&self) -> Option<&[Value]> {
        self.registered.as_ref().map(|r| r.definitions())
    }
    pub fn history(&self) -> &[Value] {
        &self.history
    }
    pub fn turn(
        &mut self,
        prompt: &str,
        provider: &mut impl Provider,
        budget: usize,
    ) -> Result<String, String> {
        run_conversation(self, prompt, provider, budget)
    }
}

impl Agent {
    pub fn turn_with_compaction(
        &mut self,
        prompt: &str,
        provider: &mut impl Provider,
        budget: usize,
        compression: &mut crate::agent::conversation_compression::Compression<'_>,
    ) -> Result<String, String> {
        crate::agent::conversation_loop::run_with_compaction(
            self,
            prompt,
            provider,
            budget,
            None,
            Some(compression),
        )
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_API_CALL_STALE_TIMEOUT", InputType::Number, None),
        Input::new("AMATERAS_API_TIMEOUT", InputType::Number, Some("1800.0")),
        Input::new("TERMINAL_ENV", InputType::Text, None),
    ]
};
