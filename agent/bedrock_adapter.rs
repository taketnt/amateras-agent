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
    convert_for_model(messages, None)
}
pub fn convert_for_model(messages: &[Value], model: Option<&str>) -> Result<Value, String> {
    let loop_start = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(0);
    let mut system = Vec::new();
    let mut rows: Vec<Value> = Vec::new();
    let mut pending = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for (position, row) in messages.iter().enumerate() {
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
                parts = replay_assistant(row, parts, model, position >= loop_start);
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
    let fields = wire_inputs::Response(response);
    let blocks = fields.output()["message"]["content"]
        .as_array()
        .ok_or("empty Converse response")?;
    let mut text = Vec::new();
    let mut reasoning = Vec::new();
    let mut details = Vec::new();
    let mut ordered = Vec::new();
    let mut calls = Vec::new();
    let mut ids = BTreeSet::new();
    for block in blocks {
        let member = required_inputs::Block(block);
        if let Ok(Value::String(s)) = member.text() {
            text.push(s.as_str());
            ordered.push(json!({"text":s}));
        } else if let Ok(reason) = member.reasoning_content() {
            let mut r = Thinking::default();
            r.absorb(reason);
            if !r.text.is_empty() {
                let mut item = json!({"type":"thinking","thinking":r.text});
                if !r.signature.is_empty() {
                    item["signature"] = json!(r.signature)
                }
                details.push(item);
                reasoning.push(r.text.clone());
            }
            if let Some(data) = &r.redacted {
                details.push(json!({"type":"redacted_thinking","data":data}));
            }
            if !r.text.is_empty() || r.redacted.is_some() || !r.signature.is_empty() {
                ordered.push(r.finish())
            }
        } else if let Ok(tool) = member.tool_use() {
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
            ordered.push(json!({"toolUse":{"toolUseId":id,"name":name,"input":tool["input"]}}));
            calls.push(build_tool_call(
                Some(id.to_owned()),
                name,
                &tool["input"],
                Value::Null,
            ));
        }
    }
    let mut provider_data = json!({"bedrock_content_blocks":ordered});
    if !details.is_empty() {
        if let Some(model) = fields.model_id().as_str().filter(|m| !m.is_empty()) {
            details.push(json!({"type":ISSUER,"model":model}))
        }
        provider_data["reasoning_details"] = Value::Array(details);
    }
    let usage = response
        .get("usage")
        .filter(|u| u.is_object())
        .map(Usage::from_converse);
    let finish = fields
        .stop_reason()
        .as_str()
        .and_then(lookup_stop_reason_to_finish_reason)
        .unwrap_or("stop");
    let finish = if !calls.is_empty() && finish == "stop" {
        "tool_calls"
    } else {
        finish
    };
    Ok(NormalizedResponse {
        content: (!text.is_empty()).then(|| text.join("\n")),
        reasoning: (!reasoning.is_empty()).then(|| reasoning.join("\n\n")),
        tool_calls: (!calls.is_empty()).then_some(calls),
        usage,
        finish_reason: finish.into(),
        provider_data,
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

const ISSUER: &str = "bedrock.native_assistant";

fn redacted_data(reason: &Value) -> Option<String> {
    let value = reason
        .get("redactedContent")
        .or_else(|| reason.get("redactedContentBase64"))?;
    if let Some(text) = value.as_str() {
        return (!text.is_empty()).then(|| text.to_owned());
    }
    let bytes = serde_json::from_value::<Vec<u8>>(value.clone()).ok()?;
    (!bytes.is_empty()).then(|| crate::native::base64::encode(&bytes))
}

fn reasoning_fields(reason: &Value) -> &Value {
    reason
        .get("reasoningText")
        .filter(|v| v.is_object())
        .unwrap_or(reason)
}

#[derive(Default)]
struct Thinking {
    text: String,
    signature: String,
    redacted: Option<String>,
}
impl Thinking {
    fn absorb(&mut self, reason: &Value) -> Option<String> {
        let fields = reasoning_fields(reason);
        let text = fields["text"].as_str().unwrap_or_default();
        self.text.push_str(text);
        self.signature
            .push_str(fields["signature"].as_str().unwrap_or_default());
        if let Some(encoded) = redacted_data(reason) {
            self.redacted = Some(encoded)
        }
        (!text.is_empty()).then(|| text.into())
    }
    fn finish(self) -> Value {
        let mut r = json!({});
        if !self.text.is_empty() {
            r["text"] = self.text.into()
        }
        if !self.signature.is_empty() {
            r["signature"] = self.signature.into()
        }
        if let Some(data) = self.redacted {
            r["redactedContentBase64"] = data.into()
        }
        json!({"reasoningContent":r})
    }
}
enum PendingBlock {
    Text(String),
    Reasoning(Thinking),
    Tool {
        id: String,
        name: String,
        input: String,
    },
}
impl PendingBlock {
    fn finish(self) -> Result<Value, String> {
        match self {
            Self::Text(s) => Ok(json!({"text":s})),
            Self::Reasoning(r) => Ok(r.finish()),
            Self::Tool { id, name, input } => {
                let args: Value = if input.trim().is_empty() {
                    json!({})
                } else {
                    serde_json::from_str(&input).map_err(|_| "invalid Converse tool JSON")?
                };
                if !args.is_object() {
                    return Err("invalid Converse tool arguments".into());
                }
                Ok(json!({"toolUse":{"toolUseId":id,"name":name,"input":args}}))
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConverseDelta {
    Text(String),
    Reasoning(String),
    ToolStarted(String),
}

/// The provider can omit starts for text and interleave fragments from different indexes.
/// Never publish a tool until its block and the whole message have both closed.
#[derive(Default)]
pub struct ConverseStream {
    pending: std::collections::BTreeMap<u64, PendingBlock>,
    closed: std::collections::BTreeMap<u64, Value>,
    current: Option<u64>,
    started: bool,
    saw_tool: bool,
    stopped: Option<String>,
    usage: Option<Value>,
    failed: bool,
}
impl ConverseStream {
    fn index(&self, event: &Value, new: bool) -> Result<u64, String> {
        if let Some(i) = event.get("contentBlockIndex") {
            return i
                .as_u64()
                .ok_or_else(|| "invalid Converse block index".into());
        }
        if let Some(i) = self.current.filter(|_| !new) {
            return Ok(i);
        }
        match self.pending.keys().chain(self.closed.keys()).max() {
            Some(i) => i
                .checked_add(1)
                .ok_or_else(|| "Converse block index overflow".into()),
            None => Ok(0),
        }
    }
    pub fn feed(&mut self, event: &Value) -> Result<Option<ConverseDelta>, String> {
        if self.failed {
            return Err("Converse stream already failed".into());
        }
        let result = self.accept(event);
        self.failed = result.is_err();
        result
    }
    fn accept(&mut self, event: &Value) -> Result<Option<ConverseDelta>, String> {
        let map = event
            .as_object()
            .filter(|m| m.len() == 1)
            .ok_or("invalid Converse event")?;
        let (name, part) = map.iter().next().ok_or("empty Converse event")?;
        if name.ends_with("Exception") || name == "error" {
            return Err("Bedrock stream reported an error".into());
        }
        if name == "metadata" {
            if let Some(usage) = part.get("usage").filter(|u| u.is_object()) {
                self.usage = Some(usage.clone())
            }
            return Ok(None);
        }
        if self.stopped.is_some() {
            return Err("unexpected event after messageStop".into());
        }
        if name == "messageStart" {
            if self.started
                || !self.pending.is_empty()
                || !self.closed.is_empty()
                || part.get("role").is_some_and(|r| r != "assistant")
            {
                return Err("invalid Converse message start".into());
            }
            self.started = true;
            return Ok(None);
        }
        if name == "messageStop" {
            if self
                .pending
                .values()
                .any(|b| matches!(b, PendingBlock::Tool { .. }))
            {
                return Err("unfinished Converse tool".into());
            }
            for (i, b) in std::mem::take(&mut self.pending) {
                self.closed.insert(i, b.finish()?);
            }
            self.stopped = Some(part["stopReason"].as_str().unwrap_or("end_turn").into());
            return Ok(None);
        }
        if !matches!(
            name.as_str(),
            "contentBlockStart" | "contentBlockDelta" | "contentBlockStop"
        ) {
            return Ok(None);
        }
        let i = self.index(part, name == "contentBlockStart")?;
        if self.closed.contains_key(&i) {
            return Err("Converse block already closed".into());
        }
        if name == "contentBlockStop" {
            if self.current == Some(i) {
                self.current = None
            }
            if let Some(b) = self.pending.remove(&i) {
                self.closed.insert(i, b.finish()?);
            }
            return Ok(None);
        }
        self.current = Some(i);
        if name == "contentBlockStart" {
            if self.pending.contains_key(&i) {
                return Err("duplicate Converse block start".into());
            }
            if let Some(t) = part["start"].get("toolUse") {
                let id = t["toolUseId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("missing tool id")?;
                let tool = t["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("missing tool name")?;
                self.pending.insert(
                    i,
                    PendingBlock::Tool {
                        id: id.into(),
                        name: tool.into(),
                        input: String::new(),
                    },
                );
                self.saw_tool = true;
                return Ok(Some(ConverseDelta::ToolStarted(tool.into())));
            }
            return Ok(None);
        }
        let d = &part["delta"];
        if let Some(s) = d["text"].as_str() {
            let PendingBlock::Text(text) = self
                .pending
                .entry(i)
                .or_insert_with(|| PendingBlock::Text(String::new()))
            else {
                return Err("mismatched Converse text block".into());
            };
            text.push_str(s);
            return Ok((!self.saw_tool && !s.is_empty()).then(|| ConverseDelta::Text(s.into())));
        }
        if let Some(tool) = d.get("toolUse") {
            let Some(PendingBlock::Tool { input, .. }) = self.pending.get_mut(&i) else {
                return Err("orphan Converse tool delta".into());
            };
            input.push_str(
                tool["input"]
                    .as_str()
                    .ok_or("invalid Converse tool fragment")?,
            );
            return Ok(None);
        }
        if let Some(reason) = d.get("reasoningContent") {
            let PendingBlock::Reasoning(r) = self
                .pending
                .entry(i)
                .or_insert_with(|| PendingBlock::Reasoning(Thinking::default()))
            else {
                return Err("mismatched Converse reasoning block".into());
            };
            return Ok(r.absorb(reason).map(ConverseDelta::Reasoning));
        }
        Ok(None)
    }
    pub fn finish(self, model: &str) -> Result<Value, String> {
        if self.failed {
            return Err("failed Converse stream".into());
        }
        let stop = self
            .stopped
            .ok_or("Bedrock stream ended before messageStop")?;
        let blocks: Vec<_> = self.closed.into_values().collect();
        if blocks.is_empty() && stop != "content_filtered" && stop != "guardrail_intervened" {
            return Err("empty Converse stream".into());
        }
        Ok(
            json!({"modelId":model,"stopReason":stop,"usage":self.usage,"output":{"message":{"role":"assistant","content":blocks}}}),
        )
    }
}

pub fn normalize_converse_stream_events(response: &Value) -> Result<NormalizedResponse, String> {
    let mut stream = ConverseStream::default();
    for event in response["stream"]
        .as_array()
        .ok_or("missing Converse stream")?
    {
        stream.feed(event)?;
    }
    normalize_converse_response(&stream.finish(response["modelId"].as_str().unwrap_or_default())?)
}

/// Never let an old sidecar replace edited visible content or resurrect a removed call.
fn replay_assistant(
    row: &Value,
    fallback: Vec<Value>,
    model: Option<&str>,
    in_loop: bool,
) -> Vec<Value> {
    let field = |key: &str| {
        row.get(key)
            .or_else(|| row["provider_data"].get(key))
            .and_then(Value::as_array)
    };
    let details = field("reasoning_details");
    let issuer = details
        .into_iter()
        .flatten()
        .find(|d| d["type"] == ISSUER)
        .and_then(|d| d["model"].as_str())
        .filter(|_| model.is_some());
    let own = issuer.is_some() && issuer == model;
    let policy = converse_replay_policy(model);
    let keep = if own && (in_loop || matches!(policy, "unsigned" | "issuer"))
        || issuer.is_none() && in_loop && policy != "issuer"
    {
        "signed"
    } else if policy == "signed"
        && issuer.is_some_and(|id| {
            !id.contains("application-inference-profile/")
                && converse_replay_policy(Some(id)) != "signed"
        })
    {
        "strip"
    } else {
        policy
    };
    if matches!(keep, "issuer" | "strip") {
        return fallback;
    }
    let mut blocks = vec![];
    let mut visible = vec![];
    let mut calls = vec![];
    let append_reason = |out: &mut Vec<Value>, r: &Value| {
        let fields = reasoning_fields(r);
        if let Some(text) = fields["text"].as_str().filter(|s| !s.trim().is_empty()) {
            let mut v = json!({"text":text});
            if keep == "signed" {
                if let Some(s) = fields["signature"].as_str().filter(|s| !s.is_empty()) {
                    v["signature"] = s.into()
                }
            }
            out.push(json!({"reasoningContent":{"reasoningText":v}}));
        }
        if keep == "signed" {
            if let Some(bytes) =
                redacted_data(r).and_then(|s| crate::native::base64::decode(&s, s.len()))
            {
                out.push(json!({"reasoningContent":{"redactedContent":bytes}}));
            }
        }
    };
    if let Some(ordered) = field("bedrock_content_blocks").filter(|b| !b.is_empty()) {
        for block in ordered {
            if let Some(t) = block["text"].as_str() {
                visible.push(t);
                blocks.push(text_block(t))
            } else if let Some(r) = block.get("reasoningContent") {
                append_reason(&mut blocks, r)
            } else if block.get("toolUse").is_some() {
                calls.push(block);
                blocks.push(block.clone())
            }
        }
        let expected = fallback.iter().filter(|b| b.get("toolUse").is_some());
        let plain = fallback
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if calls.into_iter().eq(expected) && visible.join("\n") == plain {
            return blocks;
        }
        return fallback;
    }
    for d in details.into_iter().flatten() {
        match d["type"].as_str() {
            Some("thinking") => append_reason(
                &mut blocks,
                &json!({"text":d["thinking"],"signature":d["signature"]}),
            ),
            Some("redacted_thinking") => {
                append_reason(&mut blocks, &json!({"redactedContentBase64":d["data"]}))
            }
            _ => {}
        }
    }
    blocks.extend(fallback);
    blocks
}

pub fn recover_from_redacted_reasoning_rejection(error: &str, request: &Value) -> Option<Value> {
    let lower = error.to_ascii_lowercase();
    let (_, reason) = lower.split_once("validationexception")?;
    if !reason.contains("redacted") && !reason.contains("encrypt") {
        return None;
    }
    let mut retry = request.clone();
    let rows = retry.get_mut("messages")?.as_array_mut()?;
    let mut changed = false;
    rows.retain_mut(|row| {
        let Some(items) = row.get_mut("content").and_then(Value::as_array_mut) else {
            return true;
        };
        let count = items.len();
        items.retain(|item| item["reasoningContent"].get("redactedContent").is_none());
        changed |= items.len() != count;
        count == 0 || !items.is_empty()
    });
    changed.then_some(retry)
}

pub(crate) fn apply_reasoning(model: &str, config: &Value, inference: &mut Value) -> Option<Value> {
    if config.as_object().is_none_or(|m| m.is_empty()) {
        return None;
    }
    let name = model.to_ascii_lowercase();
    if name.contains("amazon.nova-2-lite") && config["enabled"] != false {
        let effort = lookup_nova_effort(
            &config["effort"]
                .as_str()
                .unwrap_or("medium")
                .to_ascii_lowercase(),
        )
        .unwrap_or("high");
        if effort == "high" {
            for key in ["temperature", "topP", "maxTokens"] {
                inference.as_object_mut()?.remove(key);
            }
        }
        return Some(json!({"reasoningConfig":{"type":"enabled","maxReasoningEffort":effort}}));
    }
    if !name.starts_with("anthropic.claude")
        && !name
            .split_once('.')
            .is_some_and(|(_, s)| s.starts_with("anthropic.claude"))
    {
        return None;
    }
    let limit = inference["maxTokens"].as_u64();
    let mut fields =
        super::anthropic_adapter::thinking_kwargs(config, model, limit.unwrap_or_default());
    if fields["thinking"]["type"] == "enabled" {
        if !name.contains("claude-3") {
            fields["anthropic_beta"] = json!(["interleaved-thinking-2025-05-14"]);
        }
        inference["temperature"] = fields["temperature"].take();
        if limit.is_some() {
            inference["maxTokens"] = fields["max_tokens"].take();
        }
    }
    let items = fields.as_object_mut()?;
    items.retain(|k, _| matches!(k.as_str(), "thinking" | "output_config" | "anthropic_beta"));
    (!items.is_empty()).then_some(fields)
}

crate::native::patterns::compiled!(
    BEDROCK_OPENAI_HOST_PATTERN,
    r#"(?i)^bedrock-mantle\.([a-z0-9-]+)\.api\.aws$"#
);

crate::native::patterns::compiled!(
    BEDROCK_XAI_GROK_NO_SAMPLING_PATTERN,
    r#"(?i)^(?:[a-z]+\.)?xai\.grok"#
);

crate::native::patterns::compiled!(
    CACHE_POINT_PATH_PATTERN,
    r#"(?i)#/(?P<path>[A-Za-z0-9_./\[\]-]*)"#
);

crate::native::patterns::compiled!(
    CATALOG_FAMILY_ID_PATTERN,
    r#"(?:^|[./])(?:anthropic|openai|xai)\.([a-z0-9][a-z0-9.:-]*)$"#
);

crate::native::patterns::compiled!(
    APPLICATION_PROFILE_ARN_PATTERN,
    r#":application-inference-profile/"#
);

crate::native::patterns::compiled!(
    ARN_REGION_PATTERN,
    r#"(?i)^arn:[^:]+:bedrock:([a-z0-9-]+):"#
);

crate::native::inputs::fields! {
    ClientKwargs {
        base_url || "",
    }
    Kwargs {
        messages,
        model_id ["modelId"] => "",
        system,
        tool_config ["toolConfig"],
    }
    Msg {
        anthropic_content_blocks || [],
        bedrock_content_blocks,
        content,
        reasoning_content,
        reasoning_details || [],
        role => "",
        tool_call_id => "",
    }
    Payload {
        content_block_index ["contentBlockIndex"],
    }
    Response {
        inference_profile_summaries ["inferenceProfileSummaries"] => [],
        model_id ["modelId"] => "",
        output => {},
        stop_reason ["stopReason"] => "end_turn",
        usage => {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        reasoning_content ["reasoningContent"],
        text => "",
    }
    Part {
        image_url => {},
        text => "",
    }
}

pub const BOTO_CONNECT_TIMEOUT_SECONDS: usize = 60;
pub const DISCOVERY_CACHE_TTL_SECONDS: usize = 3600;
pub const BEDROCK_DEFAULT_CONTEXT_LENGTH: usize = 128_000;
pub const WORDS_PER_TOKEN: f64 = 0.9;

crate::native::inputs::fields! {
    @module runtime_inputs;
    DeltaEvent {
        delta => {},
    }
    Fields {
        thinking || {},
    }
    Profile {
        inference_profile_id ["inferenceProfileId"] || "",
        inference_profile_name ["inferenceProfileName"],
        models => [],
        status,
    }
    StartEvent {
        start => {},
    }
    Summary {
        input_modalities ["inputModalities"] => [],
        model_id ["modelId"] || "",
        model_lifecycle ["modelLifecycle"] => {},
        model_name ["modelName"],
        output_modalities ["outputModalities"] => [],
        provider_name ["providerName"] || "",
        response_streaming_supported ["responseStreamingSupported"] => false,
    }
}

crate::native::inputs::required! {
    Block {
        reasoning_content ["reasoningContent"],
        text,
        tool_use ["toolUse"],
    }
    Cached {
        models,
        timestamp,
    }
    CurrentTool {
        input_json,
        name,
        tool_use_id ["toolUseId"],
    }
    Delta {
        reasoning_content ["reasoningContent"],
        text,
        tool_use ["toolUse"],
    }
    Event {
        content_block_start ["contentBlockStart"],
        content_block_stop ["contentBlockStop"],
        message_stop ["messageStop"],
        metadata,
    }
    Gr {
        guardrail_identifier,
        guardrail_version,
    }
    Reasoning {
        reasoning_text ["reasoningText"],
        redacted_content_base64 ["redactedContentBase64"],
        text,
    }
    Start {
        tool_use ["toolUse"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Block {
        reasoning_content ["reasoningContent"],
        text ["text"],
        tool_use ["toolUse"],
    }
    CacheAt {
        messages ["messages"],
        system ["system"],
        tools ["tools"],
    }
    Delta {
        reasoning_content ["reasoningContent"],
        text ["text"],
        tool_use ["toolUse"],
    }
    Event {
        content_block_delta ["contentBlockDelta"],
        content_block_start ["contentBlockStart"],
        content_block_stop ["contentBlockStop"],
        message_stop ["messageStop"],
        metadata ["metadata"],
    }
    Kwargs {
        profile_name ["profile_name"],
    }
    Lowered {
        cachepoint ["cachepoint"],
        claude ["claude"],
        extraneous ["extraneous"],
    }
    Msg {
        accessdenied ["accessdenied"],
        invokemodelwithresponsestream ["invokemodelwithresponsestream"],
    }
    OutputMods {
        text ["TEXT"],
    }
    Path {
        toolconfig ["toolconfig"],
        tools ["tools"],
    }
    Start {
        tool_use ["toolUse"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    EnvMap {
        aws_default_region ["AWS_DEFAULT_REGION"] => "",
        aws_region ["AWS_REGION"] => "",
    }
    EventStream {
        stream => [],
    }
    Fn {
        name => "",
    }
    Gr {
        guardrail_identifier,
        guardrail_version,
        trace => "",
    }
    ImageUrl {
        url => "",
    }
    Reasoning {
        redacted_content ["redactedContent"],
        redacted_content_base64 ["redactedContentBase64"],
    }
    ReasoningConfig {
        effort => "medium",
        enabled,
    }
    Thinking {
        temperature => 1,
    }
    Tu {
        input => {},
        name => "",
        tool_use_id ["toolUseId"] => "",
    }
    UsageData {
        input_tokens ["inputTokens"] => 0,
    }
}

crate::native::inputs::assign! {
    Block {
        set_redacted_content_base64 ["redactedContentBase64"],
        set_text ["text"],
    }
    ClientKwargs {
        set_http_client ["http_client"],
    }
    Fields {
        set_anthropic_beta ["anthropic_beta"],
    }
    Inference {
        set_max_tokens ["maxTokens"],
        set_temperature ["temperature"],
    }
    InferenceConfig {
        set_stop_sequences ["stopSequences"],
    }
    Kwargs {
        set_additional_model_request_fields ["additionalModelRequestFields"],
        set_guardrail_config ["guardrailConfig"],
        set_system ["system"],
        set_timeout ["timeout"],
        set_tool_config ["toolConfig"],
    }
}

crate::native::inputs::checks! {
    Profile {
        status_is_not_active ["status"] ne => "ACTIVE",
    }
    Reasoning {
        has_redacted_content_base64 ["redactedContentBase64"] truthy,
    }
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
    }
}

crate::native::inputs::normalized! {
    EnvMap {
        aws_default_region_strip ["AWS_DEFAULT_REGION"] trim false false => "",
        aws_region_strip ["AWS_REGION"] trim false false => "",
    }
    Gr {
        trace_lower ["trace"] lower true false => "",
    }
    Profile {
        inference_profile_id_strip ["inferenceProfileId"] trim false true => "",
    }
    ReasoningConfig {
        effort_lower ["effort"] lower true false => "medium",
    }
    Summary {
        model_id_strip ["modelId"] trim false true => "",
    }
}
