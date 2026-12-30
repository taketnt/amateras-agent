use crate::{agent::conversation_loop::run_conversation, tools::todo_tool::TodoStore, Provider};
use serde_json::Value;
#[derive(Default)]
pub struct Agent {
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
}
impl Agent {
    /// Diagnostics for the last completed or stopped turn. No message text.
    pub fn retry_receipts(&self) -> &[Value] {
        &self.last_retry_receipts
    }
    /// Normalized failure decisions for the last turn, excluding provider text.
    pub fn provider_failures(&self) -> &[Value] {
        &self.provider_failures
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
