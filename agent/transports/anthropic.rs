use super::{
    base::ProviderTransport,
    types::{NormalizedResponse, ToolCall, Usage},
};
use crate::agent::{
    anthropic_adapter::build_anthropic_kwargs,
    anthropic_message_convert::{convert_messages_to_anthropic, convert_tools_to_anthropic},
};
use serde_json::{json, Value};
pub struct AnthropicTransport;
impl AnthropicTransport {
    pub fn response_finish_reason(&self, r: &Value) -> String {
        match r["stop_reason"].as_str().unwrap_or("stop") {
            "tool_use" => "tool_calls",
            "max_tokens" | "model_context_window_exceeded" => "length",
            "refusal" | "guardrail_intervened" => "content_filter",
            "end_turn" | "stop_sequence" => "stop",
            s => s,
        }
        .into()
    }
    pub fn extract_cache_stats(&self, r: &Value) -> Option<Value> {
        let u = &r["usage"];
        let read = u["cache_read_input_tokens"].as_u64().unwrap_or(0);
        let creation = u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
        (read > 0 || creation > 0).then(|| json!({"cached_tokens":read,"creation_tokens":creation}))
    }
}
impl ProviderTransport for AnthropicTransport {
    fn extract_cache_stats(&self, response: &Value) -> Option<Value> {
        AnthropicTransport::extract_cache_stats(self, response)
    }
    fn map_finish_reason(&self, reason: &str) -> String {
        self.response_finish_reason(&json!({"stop_reason":reason}))
    }
    fn api_mode(&self) -> &str {
        "anthropic_messages"
    }
    fn convert_messages(&self, messages: &[Value], params: &Value) -> Result<Value, String> {
        let (system, body) = convert_messages_to_anthropic(
            messages,
            params["base_url"].as_str().unwrap_or(""),
            params["model"].as_str().unwrap_or(""),
        );
        Ok(json!({"system":system,"messages":body}))
    }
    fn convert_tools(&self, tools: &[Value]) -> Result<Value, String> {
        Ok(Value::Array(convert_tools_to_anthropic(tools)))
    }
    fn build_kwargs(
        &self,
        model: &str,
        messages: &[Value],
        tools: Option<&[Value]>,
        params: &Value,
    ) -> Result<Value, String> {
        let mut options = json!({"max_tokens":16384});
        for k in [
            "base_url",
            "max_tokens",
            "tool_choice",
            "context_length",
            "preserve_dots",
            "reasoning_config",
            "fast_mode",
        ] {
            if !params[k].is_null() {
                options[k] = params[k].clone();
            }
        }
        build_anthropic_kwargs(model, messages, tools.unwrap_or(&[]), &options)
            .map_err(str::to_string)
    }
    fn validate_response(&self, r: &Value) -> bool {
        r["content"].as_array().is_some_and(|a| {
            !a.is_empty() || matches!(r["stop_reason"].as_str(), Some("end_turn" | "refusal"))
        })
    }
    fn normalize_response(&self, r: &Value) -> Result<NormalizedResponse, String> {
        if !self.validate_response(r) {
            return Err("invalid Anthropic response".into());
        }
        let mut text = vec![];
        let mut reasoning = vec![];
        let mut calls = vec![];
        let mut ordered = vec![];
        let mut details = vec![];
        let mut signed = false;
        for block in r["content"].as_array().into_iter().flatten() {
            let mut safe = json!({"type":block["type"]});
            match block["type"].as_str() {
                Some("text") => {
                    let s = block["text"].as_str().ok_or("invalid text block")?;
                    text.push(s);
                    safe["text"] = json!(s);
                }
                Some("thinking" | "redacted_thinking") => {
                    if block["type"] == "thinking" {
                        if let Some(s) = block["thinking"].as_str() {
                            reasoning.push(s);
                            safe["thinking"] = json!(s);
                        }
                    }
                    for k in ["signature", "data"] {
                        if let Some(v) = block[k].as_str().filter(|s| !s.is_empty()) {
                            safe[k] = json!(v);
                            signed = true;
                        }
                    }
                    details.push(safe.clone());
                }
                Some("tool_use") => {
                    let name = block["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or("missing tool name")?;
                    let id = block["id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or("missing tool ID")?;
                    if !block["input"].is_object() {
                        return Err("invalid tool input".into());
                    }
                    calls.push(ToolCall {
                        id: Some(id.into()),
                        name: name.into(),
                        arguments: block["input"].to_string(),
                        provider_data: Value::Null,
                    });
                    for k in ["id", "name", "input"] {
                        safe[k] = block[k].clone();
                    }
                }
                _ => continue,
            }
            ordered.push(safe);
        }
        let mut data = json!({});
        if signed && !calls.is_empty() {
            data["anthropic_content_blocks"] = Value::Array(ordered);
        }
        if !details.is_empty() {
            data["reasoning_details"] = Value::Array(details);
        }
        if !r["stop_details"].is_null() {
            data["stop_details"] = r["stop_details"].clone();
        }
        let usage = r["usage"].is_object().then(|| {
            let u = &r["usage"];
            let cached = u["cache_read_input_tokens"].as_u64().unwrap_or(0);
            let prompt = u["input_tokens"]
                .as_u64()
                .unwrap_or(0)
                .saturating_add(cached)
                .saturating_add(u["cache_creation_input_tokens"].as_u64().unwrap_or(0));
            let completion = u["output_tokens"].as_u64().unwrap_or(0);
            Usage {
                prompt_tokens: prompt,
                completion_tokens: completion,
                cached_tokens: cached,
                total_tokens: prompt.saturating_add(completion),
            }
        });
        Ok(NormalizedResponse {
            content: (!text.is_empty()).then(|| text.join("\n")),
            tool_calls: (!calls.is_empty()).then_some(calls),
            finish_reason: self.response_finish_reason(r),
            reasoning: (!reasoning.is_empty()).then(|| reasoning.join("\n\n")),
            usage,
            provider_data: data,
            reasoning_promotion_veto: signed,
        })
    }
}

crate::native::inputs::fields! {
    Kwargs {
        base_url,
        model,
        strip_tool_prefix => false,
        tool_names,
    }
}

crate::native::inputs::assign! {
    ProviderData {
        set_anthropic_content_blocks ["anthropic_content_blocks"],
        set_stop_details ["stop_details"],
    }
}
