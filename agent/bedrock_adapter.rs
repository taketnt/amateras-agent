//! Pure Converse wire conversion. Model selection and I/O belong to the caller.
use super::transports::types::{build_tool_call, NormalizedResponse, Usage};
use serde_json::{json, Value};
use std::collections::BTreeSet;
fn text_block(s: &str) -> Value {
    json!({"text":if s.trim().is_empty(){"(empty)"}else{s}})
}
fn contents(value: &Value) -> Result<Vec<Value>, String> {
    match value {
        Value::String(s) => Ok(vec![text_block(s)]),
        Value::Null => Ok(Vec::new()),
        Value::Array(a) => a
            .iter()
            .map(|b| {
                if b["type"] != "text" {
                    return Err("unsupported Converse block".into());
                }
                Ok(text_block(b["text"].as_str().ok_or("invalid text")?))
            })
            .collect(),
        _ => Err("invalid Converse content".into()),
    }
}
pub fn convert_messages_to_converse(messages: &[Value]) -> Result<Value, String> {
    let mut system = Vec::new();
    let mut rows: Vec<Value> = Vec::new();
    let mut pending = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for row in messages {
        let role = row["role"].as_str().ok_or("missing role")?;
        let mut parts = contents(&row["content"])?;
        if matches!(role, "system" | "developer") {
            if !rows.is_empty() {
                return Err("unexpected system message".into());
            }
            system.extend(parts);
            continue;
        }
        if !pending.is_empty() && role != "tool" {
            return Err("unresolved tool result".into());
        }
        let role = match role {
            "tool" => {
                let id = row["tool_call_id"]
                    .as_str()
                    .ok_or("missing tool result id")?;
                if !pending.remove(id) {
                    return Err("unmatched tool result".into());
                }
                if parts.is_empty() {
                    parts.push(text_block(""));
                }
                parts = vec![
                    json!({"toolResult":{"toolUseId":id,"content":parts,"status":if row["is_error"]==true{"error"}else{"success"}}}),
                ];
                "user"
            }
            "assistant" => {
                if !row["tool_calls"].is_null() {
                    for call in row["tool_calls"].as_array().ok_or("invalid tool list")? {
                        let id = call["id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or("missing call id")?;
                        if !seen.insert(id) {
                            return Err("duplicate call id".into());
                        }
                        pending.insert(id);
                        let f = &call["function"];
                        let name = f["name"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or("missing tool name")?;
                        let args = &f["arguments"];
                        let input = if let Some(s) = args.as_str() {
                            serde_json::from_str(s).map_err(|_| "invalid tool JSON")?
                        } else {
                            args.clone()
                        };
                        if !input.is_object() {
                            return Err("invalid tool arguments".into());
                        }
                        parts.push(json!({"toolUse":{"toolUseId":id,"name":name,"input":input}}));
                    }
                }
                "assistant"
            }
            "user" => "user",
            _ => return Err("unsupported role".into()),
        };
        if parts.is_empty() {
            parts.push(text_block(""));
        }
        if let Some(previous) = rows.last_mut().filter(|r| r["role"] == role) {
            previous["content"]
                .as_array_mut()
                .ok_or("bad message")?
                .extend(parts);
        } else {
            rows.push(json!({"role":role,"content":parts}));
        }
    }
    if !pending.is_empty() {
        return Err("missing tool result".into());
    }
    let mut out = json!({"messages":rows});
    if !system.is_empty() {
        out["system"] = json!(system);
    }
    Ok(out)
}
pub fn convert_tools_to_converse(tools: &[Value]) -> Result<Value, String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for t in tools {
        let f = &t["function"];
        let name = f["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .ok_or("missing tool name")?;
        if !seen.insert(name) {
            return Err("duplicate tool name".into());
        }
        let schema = f
            .get("parameters")
            .cloned()
            .unwrap_or_else(|| json!({"type":"object","properties":{}}));
        if !schema.is_object() {
            return Err("invalid schema".into());
        }
        out.push(json!({"toolSpec":{"name":name,"description":f["description"].as_str().unwrap_or(""),"inputSchema":{"json":schema}}}));
    }
    Ok(Value::Array(out))
}
pub fn normalize_converse_response(response: &Value) -> Result<NormalizedResponse, String> {
    let blocks = response["output"]["message"]["content"]
        .as_array()
        .ok_or("empty Converse response")?;
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls = Vec::new();
    let mut ids = BTreeSet::new();
    for block in blocks {
        if let Some(s) = block["text"].as_str() {
            text.push_str(s);
        } else if let Some(s) = block["reasoningContent"]["reasoningText"]["text"].as_str() {
            reasoning.push_str(s);
        } else if let Some(tool) = block.get("toolUse") {
            let id = tool["toolUseId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("missing tool id")?;
            let name = tool["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("missing tool name")?;
            if !ids.insert(id) || !tool["input"].is_object() {
                return Err("invalid tool response".into());
            }
            calls.push(build_tool_call(
                Some(id.to_owned()),
                name,
                &tool["input"],
                Value::Null,
            ));
        }
    }
    let usage = response
        .get("usage")
        .filter(|u| u.is_object())
        .map(|u| Usage {
            prompt_tokens: u["inputTokens"].as_u64().unwrap_or_default(),
            completion_tokens: u["outputTokens"].as_u64().unwrap_or_default(),
            total_tokens: u["totalTokens"].as_u64().unwrap_or_default(),
            cached_tokens: u["cacheReadInputTokens"].as_u64().unwrap_or_default(),
        });
    let finish = response["stopReason"]
        .as_str()
        .and_then(lookup_stop_reason_to_finish_reason)
        .unwrap_or("stop");
    Ok(NormalizedResponse {
        content: (!text.is_empty()).then_some(text),
        reasoning: (!reasoning.is_empty()).then_some(reasoning),
        tool_calls: (!calls.is_empty()).then_some(calls),
        usage,
        finish_reason: finish.into(),
        provider_data: json!({"bedrock_content_blocks":blocks}),
        reasoning_promotion_veto: true,
    })
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AWS_BEARER_TOKEN_BEDROCK",
        InputType::Text,
        None,
    )]
};

crate::hermes_cli::config::readers! {
    ReasoningConfig {
        enabled,
        effort => "medium",
    }
}

pub const ORDERED_CONVERSE_REPLAY_ISSUER_PATTERNS: &[&str] = &["openai.gpt-6"];

pub const ORDERED_CONVERSE_REPLAY_STRIP_PATTERNS: &[&str] =
    &["deepseek.r1", "deepseek-r1", "moonshotai.kimi-k3"];

pub fn lookup_stop_reason_to_finish_reason(key: &str) -> Option<&'static str> {
    match key {
        "end_turn" | "stop_sequence" => Some("stop"),
        "tool_use" => Some("tool_calls"),
        "max_tokens" => Some("length"),
        "content_filtered" | "guardrail_intervened" => Some("content_filter"),
        _ => None,
    }
}

pub fn lookup_nova_effort(key: &str) -> Option<&'static str> {
    match key {
        "minimal" | "low" => Some("low"),
        "medium" => Some("medium"),
        _ => None,
    }
}

pub const ORDERED_BEDROCK_OPENAI_RESPONSES_MODEL_IDS: &[&str] = &[
    "openai.gpt-6-astra",
    "openai.gpt-6.1-sol",
    "openai.gpt-6.1-terra",
    "openai.gpt-6-sol",
    "openai.gpt-6-luna",
    "openai.gpt-5.5",
    "openai.gpt-5.6-sol",
    "openai.gpt-5.6-terra",
    "openai.gpt-5.6-luna",
    "openai.gpt-5.4",
];

pub const ORDERED_NON_TOOL_CALLING_PATTERNS: &[&str] = &[
    "deepseek.r1",
    "deepseek-r1",
    "stability.",
    "cohere.embed",
    "amazon.titan-embed",
];

pub const ORDERED_CACHE_POINT_PLACEMENTS: &[&str] = &["tools", "system", "messages"];

pub const ORDERED_CACHE_POINT_PATTERNS: &[&str] = &["anthropic.claude", "amazon.nova"];

fn model_contains(model: &str, patterns: &[&str]) -> bool {
    let name = model.to_ascii_lowercase();
    patterns.iter().any(|pattern| name.contains(pattern))
}
pub fn model_supports_tool_use(model: &str) -> bool {
    !model_contains(model, ORDERED_NON_TOOL_CALLING_PATTERNS)
}
/// Pass the resolved model id for inference profiles.
pub fn model_supports_prompt_cache(model: &str) -> bool {
    model_contains(model, ORDERED_CACHE_POINT_PATTERNS)
}
pub fn converse_replay_policy(model: Option<&str>) -> &'static str {
    let Some(model) = model else { return "signed" };
    if model_contains(model, &["claude"]) {
        "signed"
    } else if model_contains(model, ORDERED_CONVERSE_REPLAY_ISSUER_PATTERNS) {
        "issuer"
    } else if model_contains(model, ORDERED_CONVERSE_REPLAY_STRIP_PATTERNS) {
        "strip"
    } else {
        "unsigned"
    }
}
pub fn cache_point_rejection_placement(message: &str) -> Option<&'static str> {
    let lower = message.to_ascii_lowercase();
    if !lower.contains("cachepoint")
        || !(lower.contains("not permitted") || lower.contains("extraneous"))
    {
        return None;
    }
    let path = lower
        .split_once("#/")
        .map(|(_, rest)| {
            rest.split(|c: char| !(c.is_ascii_alphanumeric() || "_./[]-".contains(c)))
                .next()
                .unwrap_or_default()
        })
        .unwrap_or_default();
    Some(if path.contains("toolconfig") || path.contains("tools") {
        "tools"
    } else if path.contains("system") {
        "system"
    } else if path.contains("messages") {
        "messages"
    } else {
        "tools"
    })
}
fn remove_markers(blocks: Option<&mut Value>) -> bool {
    let Some(items) = blocks.and_then(Value::as_array_mut) else {
        return false;
    };
    let n = items.len();
    items.retain(|b| {
        !b.as_object()
            .is_some_and(|m| m.len() == 1 && m.contains_key("cachePoint"))
    });
    n != items.len()
}
pub fn strip_cache_points(request: &mut Value, placement: &str) -> bool {
    match placement {
        "tools" => remove_markers(request.pointer_mut("/toolConfig/tools")),
        "system" => remove_markers(request.get_mut("system")),
        "messages" => {
            let mut changed = false;
            if let Some(messages) = request.get_mut("messages").and_then(Value::as_array_mut) {
                for m in messages {
                    changed |= remove_markers(m.get_mut("content"));
                }
            }
            changed
        }
        _ => false,
    }
}

/// Keep per-model placement failures local to the calling client.
#[derive(Default)]
pub struct CachePointRejections(BTreeSet<(String, String)>);
impl CachePointRejections {
    pub fn allowed(&self, model: &str, placement: &str) -> bool {
        !self
            .0
            .contains(&(model.to_ascii_lowercase(), placement.into()))
    }
    pub fn reset(&mut self) {
        self.0.clear()
    }
    pub fn prepare(&self, request: &mut Value) {
        let model = request["modelId"].as_str().unwrap_or_default().to_owned();
        for &placement in ORDERED_CACHE_POINT_PLACEMENTS {
            if !self.allowed(&model, placement) {
                strip_cache_points(request, placement);
            }
        }
    }
    pub fn recover(&mut self, message: &str, request: &Value) -> Option<Value> {
        let placement = cache_point_rejection_placement(message)?;
        let mut retry = request.clone();
        if !strip_cache_points(&mut retry, placement) {
            return None;
        }
        let model = request["modelId"]
            .as_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        self.0.insert((model, placement.into()));
        Some(retry)
    }
}
