use crate::{agent::conversation_loop::run_conversation, tools::todo_tool::TodoStore, Provider};
use serde_json::Value;
#[derive(Default)]
pub struct Agent {
    pub interrupts: std::sync::Arc<crate::agent::interrupt_control::InterruptControl>,
    pub tool_tally: crate::agent::turn_tool_tally::ToolTally,
    pub guardrails: crate::agent::tool_guardrails::ToolCallGuardrailController,
    pub approvals: crate::approval::gate::Gate,
    pub todos: TodoStore,
    pub(crate) history: Vec<Value>,
}
impl Agent {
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
