use super::{base::ProviderTransport, types::NormalizedResponse};
use crate::agent::bedrock_adapter as adapter;
use serde_json::{json, Value};
pub struct BedrockTransport;
impl ProviderTransport for BedrockTransport {
    fn api_mode(&self) -> &str {
        "bedrock_converse"
    }
    fn convert_messages(&self, messages: &[Value], params: &Value) -> Result<Value, String> {
        adapter::convert_for_model(messages, params["model"].as_str())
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
        let mut out = adapter::convert_for_model(messages, Some(model))?;
        let cache = params["prompt_cache"] != false && adapter::model_supports_prompt_cache(model);
        let marker = json!({"cachePoint":{"type":"default"}});
        if cache {
            if let Some(system) = out.get_mut("system").and_then(Value::as_array_mut) {
                system.push(marker.clone())
            }
            if let Some(rows) = out["messages"].as_array_mut() {
                if let Some(blocks) = rows
                    .iter_mut()
                    .rev()
                    .nth(1)
                    .and_then(|m| m["content"].as_array_mut())
                    .filter(|b| !b.is_empty())
                {
                    blocks.push(marker.clone())
                }
            }
        }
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
        if let Some(fields) =
            adapter::apply_reasoning(model, &params["reasoning_config"], &mut config)
        {
            out["additionalModelRequestFields"] = fields
        }
        if config != json!({}) {
            out["inferenceConfig"] = config
        }
        if let Some(t) = tools.filter(|t| !t.is_empty() && adapter::model_supports_tool_use(model))
        {
            let mut converted = self.convert_tools(t)?;
            if cache {
                converted
                    .as_array_mut()
                    .ok_or("invalid Converse tools")?
                    .push(marker);
            }
            out["toolConfig"] = json!({"tools":converted});
        }
        if let Some(g) = params.get("guardrail_config") {
            out["guardrailConfig"] = g.clone();
        }
        out["__bedrock_converse__"] = json!(true);
        out["__bedrock_region__"] = json!(params["region"].as_str().unwrap_or("us-east-1"));
        Ok(out)
    }
    fn normalize_response(&self, response: &Value) -> Result<NormalizedResponse, String> {
        if response.get("stream").is_some() {
            return adapter::normalize_converse_stream_events(response);
        }
        if response["choices"].is_array() {
            let mut normalized =
                super::chat_completions::ChatCompletionsTransport.normalize_response(response)?;
            if let Some(blocks) =
                response["choices"][0]["message"]["bedrock_content_blocks"].as_array()
            {
                normalized.provider_data["bedrock_content_blocks"] = json!(blocks);
            }
            normalized.reasoning_promotion_veto = true;
            return Ok(normalized);
        }
        adapter::normalize_converse_response(response)
    }
    fn validate_response(&self, response: &Value) -> bool {
        if response.get("stream").is_some() {
            return adapter::normalize_converse_stream_events(response).is_ok();
        }
        response["output"]["message"]["content"].is_array()
            || super::chat_completions::ChatCompletionsTransport.validate_response(response)
    }
    fn map_finish_reason(&self, reason: &str) -> String {
        adapter::lookup_stop_reason_to_finish_reason(reason)
            .unwrap_or("stop")
            .to_owned()
    }
}

crate::native::inputs::fields! {
    Kwargs {
        model,
    }
    Params {
        guardrail_config,
        max_tokens,
        reasoning_config,
        region => "us-east-1",
        temperature,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ProviderData {
        reasoning_details,
    }
}

crate::native::inputs::required! {
    ProviderData {
        reasoning_details,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Response {
        output ["output"],
    }
}

crate::native::inputs::assign! {
    ProviderData {
        set_reasoning_details ["reasoning_details"],
    }
}

crate::native::inputs::checks! {
    ProviderData {
        has_reasoning_details ["reasoning_details"] truthy,
    }
}
