//! Common tool and completion records. Provider-specific values stay opaque.
use serde_json::Value;
#[derive(Default, Clone, PartialEq)]
pub struct ToolCall {
    pub id: Option<String>,
    pub name: String,
    pub arguments: String,
    pub provider_data: Value,
}
impl ToolCall {
    pub fn call_id(&self) -> Option<&str> {
        self.provider_data["call_id"].as_str()
    }
    pub fn response_item_id(&self) -> Option<&str> {
        self.provider_data["response_item_id"].as_str()
    }
    pub fn codex_output_index(&self) -> Option<u64> {
        self.provider_data["_codex_output_index"].as_u64()
    }
    pub fn extra_content(&self) -> &Value {
        &self.provider_data["extra_content"]
    }
}
pub fn build_tool_call(
    id: Option<String>,
    name: &str,
    arguments: &Value,
    provider_data: Value,
) -> ToolCall {
    let arguments = arguments
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| arguments.to_string());
    ToolCall {
        id,
        name: name.into(),
        arguments,
        provider_data,
    }
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub cached_tokens: u64,
}
impl Usage {
    pub fn from_converse(usage: &Value) -> Self {
        let count = |k: &str| usage[k].as_u64().unwrap_or_default();
        let cached_tokens = count("cacheReadInputTokens");
        let prompt_tokens = count("inputTokens")
            .saturating_add(cached_tokens)
            .saturating_add(count("cacheWriteInputTokens"));
        let completion_tokens = count("outputTokens");
        Self {
            prompt_tokens,
            cached_tokens,
            completion_tokens,
            total_tokens: prompt_tokens.saturating_add(completion_tokens),
        }
    }
    pub fn from_openai(u: &Value) -> Self {
        Self {
            prompt_tokens: u["prompt_tokens"].as_u64().unwrap_or_default(),
            completion_tokens: u["completion_tokens"].as_u64().unwrap_or_default(),
            total_tokens: u["total_tokens"].as_u64().unwrap_or_default(),
            cached_tokens: u["prompt_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap_or_default(),
        }
    }
}
#[derive(Default, Clone, PartialEq)]
pub struct NormalizedResponse {
    pub content: Option<String>,
    pub tool_calls: Option<Vec<ToolCall>>,
    pub finish_reason: String,
    pub reasoning: Option<String>,
    pub usage: Option<Usage>,
    pub provider_data: Value,
    pub reasoning_promotion_veto: bool,
}
pub fn map_finish_reason(reason: Option<&str>, mapping: &[(&str, &str)]) -> String {
    mapping
        .iter()
        .find_map(|(from, to)| (Some(*from) == reason).then_some(*to))
        .unwrap_or("stop")
        .into()
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    ToolCall {
        id,
        name,
        arguments,
        provider_data => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    Usage {
        prompt_tokens => 0,
        completion_tokens => 0,
        total_tokens => 0,
        cached_tokens => 0,
    }
}
