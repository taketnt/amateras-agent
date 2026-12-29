use super::{base::ProviderTransport, types::NormalizedResponse};
use crate::agent::bedrock_adapter as adapter;
use serde_json::{json, Value};
pub struct BedrockTransport;
impl ProviderTransport for BedrockTransport {
    fn api_mode(&self) -> &str {
        "bedrock_converse"
    }
    fn convert_messages(&self, messages: &[Value], _params: &Value) -> Result<Value, String> {
        adapter::convert_messages_to_converse(messages)
    }
    fn convert_tools(&self, tools: &[Value]) -> Result<Value, String> {
        adapter::convert_tools_to_converse(tools)
    }
    fn build_kwargs(
        &self,
        model: &str,
        messages: &[Value],
        tools: Option<&[Value]>,
        params: &Value,
    ) -> Result<Value, String> {
        let mut out = self.convert_messages(messages, params)?;
        out["modelId"] = json!(model);
        let mut config = json!({});
        for (input, key) in [
            ("max_tokens", "maxTokens"),
            ("temperature", "temperature"),
            ("top_p", "topP"),
            ("stop_sequences", "stopSequences"),
        ] {
            if !params[input].is_null() {
                config[key] = params[input].clone();
            }
        }
        out["inferenceConfig"] = config;
        if let Some(t) = tools.filter(|t| !t.is_empty()) {
            out["toolConfig"] = json!({"tools":self.convert_tools(t)?});
        }
        if let Some(g) = params.get("guardrail_config") {
            out["guardrailConfig"] = g.clone();
        }
        out["__bedrock_converse__"] = json!(true);
        out["__bedrock_region__"] = json!(params["region"].as_str().unwrap_or("us-east-1"));
        Ok(out)
    }
    fn normalize_response(&self, response: &Value) -> Result<NormalizedResponse, String> {
        adapter::normalize_converse_response(response)
    }
    fn validate_response(&self, response: &Value) -> bool {
        response["output"]["message"]["content"].is_array()
    }
    fn map_finish_reason(&self, reason: &str) -> String {
        super::types::map_finish_reason(
            Some(reason),
            &[
                ("tool_use", "tool_calls"),
                ("max_tokens", "length"),
                ("guardrail_intervened", "content_filter"),
                ("content_filtered", "content_filter"),
            ],
        )
    }
}
