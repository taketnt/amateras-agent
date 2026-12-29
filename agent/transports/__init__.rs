//! Local transport registry. Registration performs no I/O.
use super::base::ProviderTransport;
pub use super::types::{build_tool_call, map_finish_reason, NormalizedResponse, ToolCall, Usage};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Default)]
pub struct TransportRegistry {
    entries: BTreeMap<String, Box<dyn ProviderTransport>>,
}
impl TransportRegistry {
    pub fn bundled() -> Self {
        let mut registry = Self::default();
        registry.register_transport(Box::new(super::anthropic::AnthropicTransport));
        registry.register_transport(Box::new(super::chat_completions::ChatCompletionsTransport));
        registry.register_transport(Box::new(super::codex::CodexTransport));
        registry
    }
    pub fn register_transport(&mut self, transport: Box<dyn ProviderTransport>) -> bool {
        let mode = transport.api_mode();
        if mode.trim().is_empty() || mode.trim() != mode {
            return false;
        }
        self.entries.insert(mode.to_owned(), transport);
        true
    }
    pub fn get_transport(&self, mode: &str) -> Option<&dyn ProviderTransport> {
        self.entries.get(mode).map(Box::as_ref)
    }
    pub fn registered_api_modes(&self) -> BTreeSet<&str> {
        self.entries.keys().map(String::as_str).collect()
    }
}
