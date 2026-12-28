use crate::{agent::conversation_loop::run_conversation, tools::todo_tool::TodoStore, Provider};
use serde_json::Value;
#[derive(Default)]
pub struct Agent {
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
