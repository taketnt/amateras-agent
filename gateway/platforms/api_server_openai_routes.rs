//! OpenAI-compatible parsing and deterministic response projection.
//! The HTTP host owns authentication, execution, durable commits and transport.
use super::api_server_media_parts::{normalize_audio_part, normalize_image_part};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(super) const LOCAL_MODEL: &str = "amateras";

fn invalid(param: &str, reason: &str) -> Value {
    let (code, message) = reason
        .split_once(':')
        .unwrap_or(("invalid_request", reason));
    json!({"error":{"message":message,"type":"invalid_request_error","param":param,"code":code}})
}
fn text_content(v: &Value, depth: usize) -> String {
    if depth > 10 {
        return String::new();
    }
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Array(a) => a
            .iter()
            .map(|p| text_content(p, depth + 1))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(_)
            if matches!(
                v["type"].as_str(),
                Some("input_text" | "text" | "output_text")
            ) =>
        {
            text_content(&v["text"], depth + 1)
        }
        Value::Object(_) => String::new(),
        _ => v.to_string(),
    }
}
pub fn normalize_multimodal_content(raw: &Value, allow_audio: bool) -> Result<Value, &'static str> {
    let Some(parts) = raw.as_array() else {
        return Ok(json!(text_content(raw, 0)));
    };
    let mut out = vec![];
    let mut media = false;
    for part in parts {
        if let Some(s) = part.as_str() {
            if !s.is_empty() {
                out.push(json!({"type":"text","text":s}));
            }
            continue;
        }
        if !part.is_object() {
            continue;
        }
        match part["type"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "input_text" | "output_text" | "text" => {
                let text = text_content(&part["text"], 0);
                if !text.is_empty() {
                    out.push(json!({"type":"text","text":text}));
                }
            }
            "image_url" | "input_image" => {
                out.push(normalize_image_part(part)?);
                media = true;
            }
            "input_audio" if allow_audio => {
                out.push(normalize_audio_part(part)?);
                media = true;
            }
            _ => {
                return Err("unsupported_content_type:Unsupported content part for this endpoint.")
            }
        }
    }
    if media {
        Ok(Value::Array(out))
    } else {
        Ok(json!(out
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")))
    }
}
pub fn parse_chat_messages(
    messages: &[Value],
    allow_audio: bool,
) -> Result<(Option<String>, Vec<Value>), Value> {
    let mut sys = vec![];
    let mut out = vec![];
    for (i, m) in messages.iter().enumerate() {
        match m["role"].as_str() {
            Some("system") => sys.push(text_content(&m["content"], 0)),
            Some(role @ ("user" | "assistant")) => {
                let content =
                    normalize_multimodal_content(&m["content"], allow_audio && role == "user")
                        .map_err(|e| invalid(&format!("messages[{i}].content"), e))?;
                out.push(json!({"role":role,"content":content}));
            }
            Some(_) => continue,
            None => {
                return Err(invalid(
                    &format!("messages[{i}]"),
                    "Expected a message with a role.",
                ))
            }
        }
    }
    Ok(((!sys.is_empty()).then(|| sys.join("\n")), out))
}
pub fn parse_responses_input(raw: &Value, allow_audio: bool) -> Result<Vec<Value>, Value> {
    if raw.is_string() {
        return Ok(vec![json!({"role":"user","content":raw})]);
    }
    let entries = raw
        .as_array()
        .ok_or_else(|| invalid("input", "Expected a string or array."))?;
    let mut out = vec![];
    for (i, m) in entries.iter().enumerate() {
        if m.is_string() {
            out.push(json!({"role":"user","content":m}));
            continue;
        }
        if !m.is_object() || m["type"] == "reasoning" {
            continue;
        }
        let role = m["role"].as_str().unwrap_or("user");
        let content = normalize_multimodal_content(&m["content"], allow_audio && role == "user")
            .map_err(|e| invalid(&format!("input[{i}].content"), e))?;
        out.push(json!({"role":role,"content":content}));
    }
    Ok(out)
}
pub fn parse_conversation_history(raw: &Value) -> Result<Vec<Value>, Value> {
    parse_history(raw, false)
}
fn parse_history(raw: &Value, audio: bool) -> Result<Vec<Value>, Value> {
    let entries = raw
        .as_array()
        .ok_or_else(|| invalid("conversation_history", "Expected an array of messages."))?;
    let mut out = vec![];
    for (i, m) in entries.iter().enumerate() {
        if m["type"] == "reasoning" {
            continue;
        }
        if !m["role"].is_string() || m.get("content").is_none() {
            return Err(invalid(
                &format!("conversation_history[{i}]"),
                "Expected role and content.",
            ));
        }
        let content = normalize_multimodal_content(&m["content"], audio && m["role"] == "user")
            .map_err(|e| invalid(&format!("conversation_history[{i}].content"), e))?;
        out.push(json!({"role":m["role"],"content":content}));
    }
    Ok(out)
}
pub fn responses_fingerprint(body: &Value) -> String {
    let mut selected = json!({});
    for k in [
        "input",
        "instructions",
        "previous_response_id",
        "conversation",
        "conversation_history",
        "model",
        "provider",
        "model_options",
        "tools",
        "truncation",
    ] {
        if k != "truncation" || !body[k].is_null() {
            selected[k] = body[k].clone();
        }
    }
    format!("{:x}", Sha256::digest(selected.to_string().as_bytes()))
}
pub fn budget_exhausted(r: &Value) -> bool {
    r["turn_exit_reason"].as_str().is_some_and(|s| {
        s.starts_with("budget_exhausted") || s.starts_with("max_iterations_reached(")
    })
}
pub fn finish_reason(r: &Value, agent_error: bool) -> &'static str {
    let error = r["error"].as_str().unwrap_or("");
    let completed = r["completed"] != false && r["interrupted"] != true;
    if r["partial"] == true && error.to_ascii_lowercase().contains("truncat") {
        "length"
    } else if agent_error || r["failed"] == true || (!completed && !error.is_empty()) {
        "error"
    } else if budget_exhausted(r) {
        "length"
    } else if completed {
        "stop"
    } else {
        "cancelled"
    }
}
pub fn response_status(result: &Value) -> &'static str {
    if result["interrupted"] == true {
        "cancelled"
    } else if result["failed"] == true
        || result["error"].as_str().is_some_and(|s| !s.is_empty())
        || result["error"].is_object()
    {
        "failed"
    } else if result["completed"] == false {
        "incomplete"
    } else {
        "completed"
    }
}
pub fn post_stream_transform(r: &Value) -> (&str, bool) {
    if r["response_transformed"] != true {
        return ("", false);
    }
    let text = r["final_response"].as_str().unwrap_or("");
    if let Some(tail) = r["pre_transform_response"]
        .as_str()
        .filter(|s| !s.is_empty())
        .and_then(|s| text.strip_prefix(s))
    {
        (tail, true)
    } else {
        (text, false)
    }
}
fn cap_text(s: &str, keep: usize) -> String {
    let n = s.chars().count();
    if n <= keep {
        return s.into();
    }
    format!(
        "{}...[{} more chars]",
        s.chars().take(keep).collect::<String>(),
        n - keep
    )
}
pub fn cap_history_tool_outputs(history: &mut [Value], max: usize) {
    if max == 0 {
        return;
    }
    for m in history {
        if m["role"] == "tool" {
            if let Some(s) = m["content"].as_str() {
                m["content"] = json!(cap_text(s, max));
            }
        } else if m["role"] == "assistant" {
            if let Some(calls) = m.get_mut("tool_calls").and_then(Value::as_array_mut) {
                for tc in calls {
                    let Some(s) = tc["function"]["arguments"]
                        .as_str()
                        .filter(|s| s.chars().count() > max)
                    else {
                        continue;
                    };
                    if let Ok(Value::Object(mut obj)) = serde_json::from_str(s) {
                        for v in obj.values_mut() {
                            if let Some(s) = v.as_str() {
                                *v = json!(cap_text(s, max));
                            }
                        }
                        tc["function"]["arguments"] = json!(Value::Object(obj).to_string());
                    }
                }
            }
        }
    }
}
pub fn build_response_conversation_history(
    prior: &[Value],
    user: &Value,
    result: &Value,
    start_index: usize,
    limit: usize,
) -> Vec<Value> {
    let mut history = prior.to_vec();
    history.push(
        result
            .get("_turn_user_row")
            .filter(|m| m.is_object())
            .cloned()
            .unwrap_or_else(|| json!({"role":"user","content":user})),
    );
    if let Some(rows) = result["messages"]
        .as_array()
        .filter(|rows| !rows.is_empty())
    {
        if start_index > 0 || result["_compressed"] == true {
            history.clear();
        }
        history.extend(rows.iter().cloned());
    } else {
        history.push(json!({"role":"assistant","content":result["final_response"]}));
    }
    let mut history =
        crate::session_rules::api_payloads::history_without_audio(&Value::Array(history))
            .as_array()
            .cloned()
            .unwrap_or_default();
    cap_history_tool_outputs(&mut history, limit);
    history
}
fn usage(u: &Value, chat: bool) -> Value {
    let input = u["input_tokens"]
        .as_u64()
        .or_else(|| u["prompt_tokens"].as_u64())
        .unwrap_or(0);
    let output = u["output_tokens"]
        .as_u64()
        .or_else(|| u["completion_tokens"].as_u64())
        .unwrap_or(0);
    let total = u["total_tokens"]
        .as_u64()
        .unwrap_or(input.saturating_add(output));
    if chat {
        json!({"prompt_tokens":input,"completion_tokens":output,"total_tokens":total})
    } else {
        json!({"input_tokens":input,"output_tokens":output,"total_tokens":total})
    }
}
pub fn chat_completion(id: &str, model: &str, created: u64, result: &Value) -> Value {
    let reason = finish_reason(result, false);
    let mut out = json!({"id":id,"object":"chat.completion","created":created,"model":model,
        "choices":[{"index":0,"message":{"role":"assistant","content":result["final_response"].as_str().unwrap_or("")},"finish_reason":reason}],
        "usage":usage(&result["usage"],true)});
    if reason != "stop" {
        let code = match reason {
            "length" if budget_exhausted(result) => "iteration_budget_exhausted",
            "length" => "output_truncated",
            _ => "agent_error",
        };
        out["amateras"] = json!({"completed":result["completed"]!=false && result["interrupted"]!=true,"partial":result["partial"]==true,"failed":result["failed"]==true,"error_code":code});
    }
    out
}
pub fn chat_chunk(
    id: &str,
    model: &str,
    created: u64,
    delta: &Value,
    finish: Option<&str>,
) -> String {
    let data = json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,"choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
    format!("data: {data}\n\n")
}
pub const SSE_DONE: &str = "data: [DONE]\n\n";
pub const SSE_KEEPALIVE: &str = ": keepalive\n\n";

use super::api_server_response_identity::identify_output;
pub use super::api_server_turn_boundary::response_turn_start_index;
fn message_item(text: &str) -> Value {
    json!({"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":text}]})
}
/// Project only authorized tool details. Hidden reasoning stays outside the public response.
pub fn extract_output_items(
    result: &Value,
    start: usize,
    response_id: &str,
    tool_projection: impl Fn(&Value) -> Option<Value>,
) -> Result<Vec<Value>, &'static str> {
    let mut items = vec![];
    for m in result["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .skip(start)
    {
        if m["display_kind"] == "hidden" {
            continue;
        }
        if m["role"] == "assistant" {
            for call in m["tool_calls"].as_array().into_iter().flatten() {
                if let Some(clean) = tool_projection(call) {
                    items.push(json!({"type":"function_call","status":"completed","name":clean["function"]["name"],
                        "arguments":clean["function"]["arguments"],"call_id":clean["id"]}));
                }
            }
        } else if m["role"] == "tool" {
            if let Some(clean) = tool_projection(m) {
                items.push(json!({"type":"function_call_output","status":"completed","output":clean["content"],"call_id":clean["tool_call_id"]}));
            }
        }
    }
    items.push(message_item(
        result["final_response"].as_str().unwrap_or(""),
    ));
    identify_output(&items, response_id)
}
pub fn trim_tool_items(items: &mut [Value]) {
    for item in items {
        if item["type"] == "function_call" {
            let mut args = match item["arguments"].as_str() {
                Some(s) => serde_json::from_str(s).unwrap_or(Value::Null),
                None => item["arguments"].clone(),
            };
            if args.is_object() {
                for key in ["content", "query", "pattern", "old_string", "new_string"] {
                    if let Some(n) = args[key]
                        .as_str()
                        .map(|s| s.chars().count())
                        .filter(|n| *n > 500)
                    {
                        args[key] = json!(format!("[{n} chars truncated for response.completed]"));
                    }
                }
                item["arguments"] = json!(args.to_string());
            }
        } else if item["type"] == "function_call_output"
            && item["output"][0]["type"] == "input_text"
        {
            if let Some(s) = item["output"][0]["text"]
                .as_str()
                .filter(|s| s.chars().count() > 1000)
            {
                item["output"] = json!([{"type":"input_text","text":cap_text(s,500)}]);
            }
        }
    }
}
pub fn response_envelope(
    id: &str,
    model: &str,
    created: u64,
    status: &str,
    output: &[Value],
    tokens: &Value,
) -> Value {
    let mut e = json!({"id":id,"object":"response","created_at":created,"model":model,"status":status,"output":output});
    if status != "in_progress" {
        e["usage"] = usage(tokens, false);
    }
    if status == "failed" {
        e["error"] =
            json!({"type":"server_error","code":"agent_error","message":"Agent request failed."});
    }
    e
}
/// Materialize replay frames from a terminal snapshot after the host has verified the request binding.
pub fn response_frames(env: &Value) -> Result<Vec<Value>, &'static str> {
    let status = env["status"].as_str().ok_or("missing response status")?;
    if !matches!(status, "completed" | "failed" | "incomplete" | "cancelled") {
        return Err("response not terminal");
    }
    let created = response_envelope(
        env["id"].as_str().ok_or("missing response ID")?,
        env["model"].as_str().unwrap_or(""),
        env["created_at"].as_u64().unwrap_or(0),
        "in_progress",
        &[],
        &Value::Null,
    );
    let mut frames =
        vec![json!({"type":"response.created","response":created,"sequence_number":0})];
    for (i, item) in env["output"].as_array().into_iter().flatten().enumerate() {
        let mut added = item.clone();
        if !added.is_object() {
            return Err("invalid response item");
        }
        let commentary = item["type"] == "message" && item["phase"] == "commentary";
        if item["type"] != "function_call_output" && !commentary {
            added["status"] = json!("in_progress");
        }
        if item["type"] == "reasoning" {
            added["summary"] = json!([]);
        }
        if item["type"] == "message" && !commentary {
            added["content"] = json!([]);
        }
        frames.push(json!({"type":"response.output_item.added","output_index":i,"item":added,"sequence_number":frames.len()}));
        if item["type"] == "reasoning" {
            for (j, part) in item["summary"].as_array().into_iter().flatten().enumerate() {
                if part["type"] != "summary_text" {
                    continue;
                }
                let Some(text) = part["text"].as_str() else {
                    continue;
                };
                for mut frame in summary_frames(item, i, j, text) {
                    frame["sequence_number"] = frames.len().into();
                    frames.push(frame);
                }
            }
        }
        if item["type"] == "message" && !commentary {
            for (j, part) in item["content"].as_array().into_iter().flatten().enumerate() {
                if let Some(s) = part["text"].as_str() {
                    frames.push(json!({"type":"response.output_text.delta","delta":s,"output_index":i,"content_index":j,"item_id":item["id"],"sequence_number":frames.len(),"logprobs":[]}));
                    frames.push(json!({"type":"response.output_text.done","text":s,"output_index":i,"content_index":j,"item_id":item["id"],"sequence_number":frames.len(),"logprobs":[]}));
                }
            }
        }
        frames.push(json!({"type":"response.output_item.done","output_index":i,"item":item,"sequence_number":frames.len()}));
    }
    frames.push(
        json!({"type":format!("response.{status}"),"response":env,"sequence_number":frames.len()}),
    );
    Ok(frames)
}
fn summary_frames(item: &Value, index: usize, part: usize, text: &str) -> [Value; 4] {
    let mut frames = [
        json!({"type":"response.reasoning_summary_part.added","part":{"type":"summary_text","text":""}}),
        json!({"type":"response.reasoning_summary_text.delta","delta":text}),
        json!({"type":"response.reasoning_summary_text.done","text":text}),
        json!({"type":"response.reasoning_summary_part.done","part":{"type":"summary_text","text":text}}),
    ];
    for frame in &mut frames {
        frame["output_index"] = index.into();
        frame["item_id"] = item["id"].clone();
        frame["summary_index"] = part.into();
    }
    frames
}

/// A per-response event sequence. The host must commit terminal frames before publication.
pub struct ResponsesStream {
    response_id: String,
    counters: super::api_server_response_identity::Counters,
    model: String,
    created: u64,
    items: Vec<Value>,
    events: Vec<Value>,
    pending: std::collections::HashMap<String, usize>,
    summary: Option<(usize, String)>,
    message: Option<usize>,
    text: String,
    terminal: Option<Value>,
}
impl ResponsesStream {
    pub fn new(response_id: &str, model: &str, created: u64) -> Self {
        let env = response_envelope(
            response_id,
            model,
            created,
            "in_progress",
            &[],
            &Value::Null,
        );
        Self {
            response_id: response_id.into(),
            counters: Default::default(),
            model: model.into(),
            created,
            items: vec![],
            events: vec![json!({"type":"response.created","sequence_number":0,"response":env})],
            pending: Default::default(),
            summary: None,
            message: None,
            text: String::new(),
            terminal: None,
        }
    }
    /// The local observer only authorizes lifecycle information. Never
    /// forward provider arguments, result text, debug fields or tool previews.
    pub(super) fn observe_local(&mut self, event: &Value) {
        let Some(name) = event["tool"]
            .as_str()
            .filter(|s| !s.is_empty() && !s.starts_with('_'))
        else {
            return;
        };
        let Some(id) = event["tool_call_id"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        match event["event"].as_str() {
            Some("tool.started") if self.pending.is_empty() && self.items.len() < 512 => {
                let _ = self.emit_tool_started(id, name, "{}");
            }
            Some("tool.completed")
                if self
                    .pending
                    .get(id)
                    .is_some_and(|&i| self.items[i]["name"] == name) =>
            {
                let text = if event["error"] == true {
                    "failed"
                } else {
                    "completed"
                };
                let _ = self.emit_tool_completed(id, text);
            }
            _ => {}
        }
    }
    pub(super) fn committed_tools(&self) -> Vec<Value> {
        let mut items = self.items.clone();
        if !self.pending.is_empty() {
            items.pop();
        }
        items
    }
    pub fn events(&self) -> &[Value] {
        &self.events
    }
    fn emit(&mut self, kind: &str, mut data: Value) {
        data["sequence_number"] = json!(self.events.len());
        data["type"] = json!(kind);
        self.events.push(data);
    }
    fn add(&mut self, item: Value) -> Result<usize, &'static str> {
        if self.terminal.is_some() {
            return Err("response already settled");
        }
        let i = self.items.len();
        let mut item = item;
        item["id"] = super::api_server_response_identity::next_item_id(
            &self.response_id,
            &mut self.counters,
            item["type"].as_str().ok_or("missing output type")?,
            item["call_id"].as_str(),
            item["phase"] == "commentary",
        )?
        .into();
        self.emit(
            "response.output_item.added",
            json!({"output_index":i,"item":item}),
        );
        self.items.push(item);
        Ok(i)
    }
    fn done(&mut self, i: usize) {
        self.items[i]["status"] = json!("completed");
        self.emit(
            "response.output_item.done",
            json!({"output_index":i,"item":self.items[i]}),
        );
    }
    /// Only a summary approved for display by the host may enter this
    /// channel. Private provider reasoning is never read from the result.
    pub fn emit_summary_delta(&mut self, text: &str) -> Result<(), &'static str> {
        if self.terminal.is_some() {
            return Err("response already settled");
        }
        if text.is_empty() {
            return Ok(());
        }
        let (i, first) = if let Some((i, buf)) = self.summary.as_mut() {
            buf.push_str(text);
            (*i, false)
        } else {
            let i = self.add(json!({"type":"reasoning","status":"in_progress","summary":[]}))?;
            self.summary = Some((i, text.into()));
            (i, true)
        };
        let [added, delta, _, _] = summary_frames(&self.items[i], i, 0, text);
        if first {
            self.emit("response.reasoning_summary_part.added", added);
        }
        self.emit("response.reasoning_summary_text.delta", delta);
        Ok(())
    }
    fn close_summary(&mut self) {
        if let Some((i, text)) = self.summary.take() {
            let [_, _, done, part] = summary_frames(&self.items[i], i, 0, &text);
            self.items[i]["summary"] = json!([part["part"]]);
            self.emit("response.reasoning_summary_text.done", done);
            self.emit("response.reasoning_summary_part.done", part);
            self.done(i);
        }
    }
    pub fn emit_text_delta(&mut self, text: &str) -> Result<(), &'static str> {
        if self.terminal.is_some() {
            return Err("response already settled");
        }
        self.close_summary();
        let i = if let Some(i) = self.message {
            i
        } else {
            let i = self.add(
                json!({"type":"message","role":"assistant","status":"in_progress","content":[]}),
            )?;
            self.message = Some(i);
            i
        };
        self.text.push_str(text);
        self.emit("response.output_text.delta",json!({"item_id":self.items[i]["id"],"output_index":i,"content_index":0,"delta":text,"logprobs":[]}));
        Ok(())
    }
    pub fn emit_commentary(&mut self, text: &str) -> Result<(), &'static str> {
        self.close_summary();
        let mut item = message_item(text);
        item["phase"] = json!("commentary");
        let i = self.add(item)?;
        self.done(i);
        Ok(())
    }
    pub fn emit_tool_started(
        &mut self,
        call_id: &str,
        name: &str,
        approved_arguments: &str,
    ) -> Result<(), &'static str> {
        if call_id.is_empty() || self.pending.contains_key(call_id) {
            return Err("missing or duplicate tool call ID");
        }
        self.close_summary();
        let i=self.add(json!({"type":"function_call","status":"in_progress","call_id":call_id,"name":name,"arguments":approved_arguments}))?;
        self.pending.insert(call_id.into(), i);
        Ok(())
    }
    pub fn emit_tool_completed(
        &mut self,
        call_id: &str,
        approved_text: &str,
    ) -> Result<(), &'static str> {
        if self.terminal.is_some() {
            return Err("response already settled");
        }
        let i = self
            .pending
            .remove(call_id)
            .ok_or("unmatched tool result")?;
        self.done(i);
        let j=self.add(json!({"type":"function_call_output","status":"completed","call_id":call_id,"output":[{"type":"input_text","text":approved_text}]}))?;
        self.done(j);
        Ok(())
    }
    pub fn finish(&mut self, result: &Value) -> Result<Value, &'static str> {
        if let Some(env) = &self.terminal {
            return Ok(env.clone());
        }
        self.close_summary();
        let mut status = response_status(result);
        if !self.pending.is_empty() && status == "completed" {
            status = "incomplete";
        }
        let final_text = result["final_response"].as_str().unwrap_or("");
        if self.message.is_none() && !final_text.is_empty() {
            self.emit_text_delta(final_text)?;
        }
        if let Some(i) = self.message {
            if result["response_transformed"] == true {
                self.text = final_text.into();
            }
            self.items[i]["content"] = json!([{"type":"output_text","text":self.text}]);
            self.emit("response.output_text.done",json!({"item_id":self.items[i]["id"],"output_index":i,"content_index":0,"text":self.text,"logprobs":[]}));
            self.done(i);
        }
        for i in self.pending.values() {
            self.items[*i]["status"] = json!("incomplete");
        }
        trim_tool_items(&mut self.items);
        let env = response_envelope(
            &self.response_id,
            &self.model,
            self.created,
            status,
            &self.items,
            &result["usage"],
        );
        self.emit(&format!("response.{status}"), json!({"response":env}));
        self.terminal = Some(env.clone());
        Ok(env)
    }
}
pub fn sse_frame(data: &Value) -> Result<String, &'static str> {
    let event = data["type"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
        .ok_or("invalid SSE event")?;
    Ok(format!("event: {event}\ndata: {data}\n\n"))
}

// Validate the closed text-only subset before normalization. In particular,
// no tool call, approval metadata or hidden model state can enter history.
fn validate_local_messages(
    rows: &[Value],
    implicit_user: bool,
    system: bool,
) -> Result<(), &'static str> {
    let invalid = "unsupported_request";
    for turn in rows {
        // Responses clients can feed output items back verbatim. Only the
        // role and normalized content survive the conversion to model history.
        if (implicit_user && turn.is_string()) || (!system && turn["type"] == "reasoning") {
            continue;
        }
        let output = !system && turn["type"] == "message" && turn["role"] == "assistant";
        if turn.as_object().is_none_or(|obj| {
            obj.iter().any(|(key, v)| match key.as_str() {
                "role" | "content" | "type" => false,
                "id" if output => v
                    .as_str()
                    .is_none_or(|s| s.trim().is_empty() || s.chars().any(char::is_control)),
                "status" if output => v != "completed",
                _ => true,
            })
        }) || turn.get("type").is_some_and(|t| t != "message")
        {
            return Err(invalid);
        }
        match turn.get("role") {
            None if implicit_user && rows.len() == 1 => {}
            Some(role) if role == "user" || role == "assistant" || (system && role == "system") => {
            }
            _ => return Err(invalid),
        }
        let content = &turn["content"];
        if content.is_string() {
            continue;
        }
        for part in content.as_array().ok_or(invalid)? {
            if part.is_string() {
                continue;
            }
            if part["type"] == "input_audio"
                && turn["role"] != "assistant"
                && turn["role"] != "system"
            {
                super::api_server_media_parts::validate_local_audio(part)?;
                continue;
            }
            if matches!(part["type"].as_str(), Some("image_url" | "input_image"))
                && turn["role"] != "assistant"
                && turn["role"] != "system"
            {
                super::api_server_media_parts::validate_local_image(part)?;
                continue;
            }
            if !part["type"]
                .as_str()
                .is_some_and(super::api_server::matches_text_part_types)
                || !part["text"].is_string()
                || part.as_object().is_none_or(|obj| {
                    obj.iter().any(|(k, v)| match k.as_str() {
                        "type" | "text" => false,
                        "annotations" | "logprobs" if output && part["type"] == "output_text" => {
                            !v.is_array()
                        }
                        _ => true,
                    })
                })
            {
                return Err(invalid);
            }
        }
    }
    Ok(())
}

/// The local executor runs one call at a time. Match completion only to a
/// start already emitted on this connection, including after backlog eviction.
#[derive(Default)]
pub(super) struct ChatToolProgress {
    active: Option<(String, String)>,
}
impl ChatToolProgress {
    pub(super) fn frame(&mut self, event: &Value) -> Option<String> {
        let tool = event["tool"].as_str().filter(|v| !v.starts_with('_'))?;
        let id = event["tool_call_id"].as_str().filter(|id| !id.is_empty())?;
        let data = match event["event"].as_str()? {
            "tool.started" => {
                self.active = Some((tool.to_owned(), id.to_owned()));
                let emoji = if tool == "todo_list" { "📋" } else { "⚡" };
                json!({"tool":tool,"emoji":emoji,"label":tool,"toolCallId":id,"status":"running"})
            }
            "tool.completed"
                if self
                    .active
                    .as_ref()
                    .is_some_and(|(name, call)| name == tool && call == id) =>
            {
                self.active = None;
                json!({"tool":tool,"toolCallId":id,"status":"completed"})
            }
            _ => return None,
        };
        Some(format!("event: hermes.tool.progress\ndata: {data}\n\n"))
    }
}

/// One local turn. Both wire formats share the same durable run and key binding.
#[derive(Clone)]
pub struct CompletionRequest {
    pub(super) store: bool,
    pub(super) responses: bool,
    pub(super) previous: Option<String>,
    pub(super) conversation: Option<String>,
    pub(super) explicit_history: bool,
    pub(super) truncate: bool,
    pub history: Vec<Value>,
    pub(super) context_id: Option<String>,
    pub(super) options: Value,
    pub input: Value,
    pub stream: bool,
    pub chat: bool,
    pub include_usage: bool,
}
pub(super) fn failed_response(state: &Value) -> Value {
    let id = format!("resp_{}", state["run_id"].as_str().unwrap_or_default());
    let mut env = response_envelope(
        &id,
        LOCAL_MODEL,
        state["created_at"].as_f64().unwrap_or_default() as u64,
        "failed",
        &[],
        &state["usage"],
    );
    let code = if state["status"] == "waiting_for_approval" {
        "approval_required"
    } else {
        "run_error"
    };
    env["error"] = json!({"type":"server_error","code":code,"message":"Run did not complete","run_id":state["run_id"]});
    env["store"] = true.into();
    env
}

impl CompletionRequest {
    pub(super) fn initial_response(&self, state: &Value) -> Result<Value, &'static str> {
        let (id, created) = self.identity(state)?;
        let mut env =
            response_envelope(&id, LOCAL_MODEL, created, "in_progress", &[], &Value::Null);
        env["store"] = self.store.into();
        Ok(env)
    }
    pub fn parse(body: &Value, chat: bool) -> Result<Self, &'static str> {
        Self::parse_local(body, chat, false, false)
    }

    pub(super) fn parse_run(body: &Value, audio: bool) -> Result<Self, &'static str> {
        let invalid = "invalid_request";
        if body.as_object().ok_or(invalid)?.keys().any(|k| {
            !matches!(
                k.as_str(),
                "input"
                    | "instructions"
                    | "conversation_history"
                    | "previous_response_id"
                    | "model_options"
                    | "if_busy"
            )
        }) {
            return Err(invalid);
        }
        Self::parse_local(body, false, true, audio).map_err(|_| invalid)
    }

    pub(super) fn parse_local(
        body: &Value,
        chat: bool,
        run: bool,
        audio: bool,
    ) -> Result<Self, &'static str> {
        let invalid = "unsupported_request";
        let field = if chat { "messages" } else { "input" };
        let mut stream = false;
        let mut include_usage = false;
        for (key, v) in body.as_object().ok_or(invalid)? {
            match key.as_str() {
                "model" if v == LOCAL_MODEL => {}
                "model_options" => {}
                "if_busy" if run => {}
                "store" if v == false || (!chat && v == true) => {}
                "previous_response_id" | "conversation"
                    if !chat
                        && v.as_str()
                            .is_some_and(|id| !id.trim().is_empty() && id.len() <= 255) => {}
                "stream" => {
                    stream = super::api_server_request_options::request_flag(v).ok_or(invalid)?
                }
                "stream_options" if chat => {
                    let flags = v.as_object().ok_or(invalid)?;
                    for (name, value) in flags {
                        if name != "include_usage" {
                            return Err(invalid);
                        }
                        include_usage = super::api_server_request_options::request_flag(value)
                            .ok_or(invalid)?;
                    }
                }
                "conversation_history" if !chat && v.is_array() => {}
                "instructions" if !chat && v.is_string() => {}
                "truncation" if !chat && (v == "auto" || v == "disabled") => {}
                k if k == field => {}
                _ => return Err(invalid),
            }
        }
        if !stream && body.get("stream_options").is_some() {
            return Err(invalid);
        }
        let raw = &body[field];
        let options = super::api_server_request_options::local_turn_options(body)?;
        let mut context = json!({});
        if !options.is_null() {
            context["model_options"] = options.clone();
        }
        let rows = if chat {
            let messages = raw.as_array().ok_or(invalid)?;
            validate_local_messages(messages, false, true)?;
            let (system, rows) = parse_chat_messages(messages, audio).map_err(|_| invalid)?;
            context["instructions"] = json!(system);
            rows
        } else {
            if let Some(items) = raw.as_array() {
                validate_local_messages(items, true, false)?;
            }
            if let Some(items) = body["conversation_history"].as_array() {
                validate_local_messages(items, false, false)?;
                context["conversation_history"] = Value::Array(
                    parse_history(&body["conversation_history"], audio).map_err(|_| invalid)?,
                );
            }
            context["instructions"] = body["instructions"].clone();
            context["truncation"] = body["truncation"].clone();
            parse_responses_input(raw, audio).map_err(|_| invalid)?
        };
        if rows
            .iter()
            .chain(
                context["conversation_history"]
                    .as_array()
                    .into_iter()
                    .flatten(),
            )
            .any(|m| {
                !m["content"].is_array()
                    && m["content"].as_str().is_none_or(|s| s.trim().is_empty())
            })
        {
            return Err(invalid);
        }
        // Bind retries to all supplied history, even messages dropped by
        // automatic truncation. Keep the original one-message key encoding.
        let store = body["store"] == true;
        let previous = body["previous_response_id"].as_str();

        let conversation = body["conversation"].as_str();
        if let Some(name) = conversation {
            if previous.is_some() || name.chars().any(char::is_control) {
                return Err(invalid);
            }
            context["conversation"] = name.into();
        }
        if let Some(id) = previous {
            context["previous_response_id"] = id.into();
        }
        let context_id = if run {
            // Runs bind the complete wire body, including overridden history.
            None
        } else if store
            || !options.is_null()
            || conversation.is_some()
            || previous.is_some()
            || rows.len() > 1
            || context["conversation_history"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
            || context["instructions"].is_string()
            || context["truncation"].is_string()
        {
            context["input"] = json!(rows);
            let hash = responses_fingerprint(&context);
            Some(if store {
                format!("stored:{hash}")
            } else {
                hash
            })
        } else {
            None
        };
        // Resolve the parent only after checking for a durable replay.
        context
            .as_object_mut()
            .unwrap()
            .remove("previous_response_id");
        // Runs use earlier input rows only when neither history source wins.
        // Responses instead append earlier rows to the selected history.
        let explicit_history = context["conversation_history"]
            .as_array()
            .is_some_and(|v| !v.is_empty());
        let messages = if run && (explicit_history || previous.is_some()) {
            rows.last().map(std::slice::from_ref).ok_or(invalid)?
        } else {
            &rows
        };
        let mut prepared =
            super::api_server_response_admissions::prepare_context(&context, messages, None, "")
                .map_err(|_| invalid)?;
        let input = required_inputs::Context(&prepared)
            .user_message()
            .map_err(|_| invalid)?
            .clone();
        let mut history = prepared["conversation_history"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        if let Some(system) = prepared["instructions"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
        {
            history.insert(0, json!({"role":"system","content":system}));
        }
        Ok(Self {
            store,
            responses: !run && !chat,
            previous: previous.map(str::to_owned),
            conversation: conversation.map(str::to_owned),
            explicit_history,
            truncate: body["truncation"] == "auto",
            history,
            context_id,
            options,
            input,
            stream,
            chat,
            include_usage,
        })
    }
    fn identity(&self, state: &Value) -> Result<(String, u64), &'static str> {
        let id = state["run_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing run id")?;
        let prefix = if self.chat { "chatcmpl-" } else { "resp_" };
        Ok((
            format!("{prefix}{id}"),
            state["created_at"].as_f64().unwrap_or_default() as u64,
        ))
    }
    pub(super) fn local_stream(&self, state: &Value) -> Option<ResponsesStream> {
        if !self.responses {
            return None;
        }
        let (id, created) = self.identity(state).ok()?;
        Some(ResponsesStream::new(&id, LOCAL_MODEL, created))
    }
    pub fn snapshot(&self, state: &Value) -> Result<Value, &'static str> {
        let (id, created) = self.identity(state)?;
        if state["status"] != "completed" {
            return Err("run not completed");
        }
        let output = state["output"].as_str().ok_or("missing output")?;
        if self.chat {
            return Ok(chat_completion(
                &id,
                "amateras",
                created,
                &json!({"completed":true,"final_response":output,"usage":state["usage"]}),
            ));
        }
        let item = json!({"id":format!("msg_{}",state["run_id"].as_str().unwrap_or_default()),"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":output,"annotations":[]}]});
        let mut items = state["response_items"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        items.push(item);
        let mut env = response_envelope(
            &id,
            "amateras",
            created,
            "completed",
            &items,
            &state["usage"],
        );
        env["store"] = self.store.into();
        env["error"] = Value::Null;
        Ok(env)
    }
    pub fn initial_frames(&self, state: &Value) -> Result<String, &'static str> {
        let (id, created) = self.identity(state)?;
        if self.chat {
            return Ok(chat_chunk(
                &id,
                "amateras",
                created,
                &json!({"role":"assistant","content":""}),
                None,
            ));
        }
        let env = self.initial_response(state)?;
        sse_frame(&json!({"type":"response.created","response":env,"sequence_number":0}))
    }
    /// Emit only the committed answer. Drafts can be invalidated by approval, a retry, or a failed write.
    pub fn terminal_frames(&self, state: &Value) -> Result<String, &'static str> {
        self.terminal_after(state, 0)
    }
    pub(super) fn terminal_after(
        &self,
        state: &Value,
        emitted: usize,
    ) -> Result<String, &'static str> {
        let (id, created) = self.identity(state)?;
        if state["status"] == "running" {
            return Err("run not terminal");
        }
        if state["status"] != "completed" {
            let mut env = failed_response(state);
            if self.chat {
                return Ok(format!(
                    "data: {}\n\n{SSE_DONE}",
                    json!({"error":env["error"]})
                ));
            }
            env["store"] = self.store.into();
            return sse_frame(
                &json!({"type":"response.failed","sequence_number":emitted+1,"response":env}),
            );
        }
        let snapshot = self.snapshot(state)?;
        if !self.chat {
            let mut wire = String::new();
            for frame in response_frames(&snapshot)?.iter().skip(1 + emitted) {
                wire.push_str(&sse_frame(frame)?);
            }
            return Ok(wire);
        }
        let mut wire = chat_chunk(
            &id,
            "amateras",
            created,
            &json!({"content":state["output"]}),
            None,
        );
        wire.push_str(&chat_chunk(
            &id,
            "amateras",
            created,
            &json!({}),
            Some("stop"),
        ));
        if self.include_usage {
            let last = json!({"id":id,"object":"chat.completion.chunk","created":created,"model":"amateras","choices":[],"usage":snapshot["usage"]});
            wire.push_str(&format!("data: {last}\n\n"));
        }
        wire.push_str(SSE_DONE);
        Ok(wire)
    }
}

crate::native::inputs::fields! {
    Body {
        conversation,
        input,
        instructions,
        messages,
        model,
        previous_response_id,
        store,
        stream,
        truncation,
    }
    Msg {
        reasoning,
        tool_call_id => "",
        tool_calls,
    }
    Payload {
        arguments => {},
        name => "",
        result => "",
        tool_call_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        function,
    }
    Data {
        item => {},
        item_id,
    }
    Item {
        content => "",
        output => [],
        role => "user",
        type_field ["type"],
    }
    Record {
        response,
    }
    Result {
        compressed ["_compressed"],
        failed,
        failure_reason,
        interrupted,
        notification_presentation_suppressed ["_notification_presentation_suppressed"],
        partial,
        pre_transform_response || "",
        response_transformed,
        session_id,
        turn_exit_reason || "",
        turn_user_row ["_turn_user_row"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Context {
        selection,
    }
    Overrides {
        requested_model,
    }
    Route {
        model,
    }
}

crate::native::inputs::required! {
    Context {
        conversation_history,
        instructions,
        run_agent,
        run_kwargs,
        session_id,
        user_message,
    }
    Data {
        item,
        output_index,
    }
    Entry {
        content,
        role,
    }
    ErrBody {
        error,
    }
    Item {
        id,
    }
    Msg {
        tool_calls,
    }
    NotFound {
        error,
    }
    OutputItem {
        id,
    }
    Pending {
        call_id,
        item_id,
    }
    Replay {
        response,
    }
    ResponseData {
        choices,
        output,
        status,
    }
    Result {
        error,
    }
    Route {
        model,
    }
    Rs {
        item,
        output_index,
        parts,
    }
    Stored {
        response,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        output_index ["output_index"],
        sequence_number ["sequence_number"],
    }
    Entry {
        content ["content"],
        role ["role"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Overrides {
        requested_model_or_requested_provider ["requested_model", "requested_provider"],
    }
    Result {
        failed_or_error ["failed", "error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Chosen {
        route,
    }
    Cm {
        content => "",
        role,
    }
    First {
        text => "",
        type_field ["type"],
    }
    Fn {
        arguments,
    }
    Projected {
        display_kind,
    }
    Replay {
        events,
        fingerprint,
    }
    ResponseEnv {
        status,
    }
    Selection {
        requested_model,
    }
    Tc {
        function => {},
    }
}

crate::native::inputs::assign! {
    Data {
        set_sequence_number ["sequence_number"],
    }
    FinishChunk {
        set_error ["error"],
        set_model ["model"],
    }
    First {
        set_text ["text"],
    }
    Item {
        set_arguments ["arguments"],
        set_output ["output"],
    }
    ResponseData {
        set_error ["error"],
        set_output ["output"],
    }
    RunKwargs {
        set_notification_category ["notification_category"] => "diagnostic",
    }
}

crate::native::inputs::checks! {
    Cm {
        role_is_user ["role"] eq => "user",
    }
    First {
        type_is_input_text ["type"] eq => "input_text",
    }
    Item {
        type_is_function_call ["type"] eq => "function_call",
        type_is_function_call_output ["type"] eq => "function_call_output",
        type_is_reasoning ["type"] eq => "reasoning",
    }
    Msg {
        role_is_assistant ["role"] eq => "assistant",
        role_is_tool ["role"] eq => "tool",
    }
    Overrides {
        has_requested_model ["requested_model"] truthy,
    }
    Projected {
        display_kind_is_not_hidden ["display_kind"] ne => "hidden",
    }
    Record {
        response_is_not_null ["response"] ne => null,
    }
    ResponseEnv {
        status_is_incomplete ["status"] eq => "incomplete",
        status_is_not_in_progress ["status"] ne => "in_progress",
    }
    Result {
        completed_is_false ["completed"] eq => false,
        failure_reason_is_not_model_not_found ["failure_reason"] ne => "model_not_found",
        has_error ["error"] truthy,
        has_failed ["failed"] truthy,
        has_interrupted ["interrupted"] truthy,
        notification_presentation_suppressed_is_true ["_notification_presentation_suppressed"] eq => true,
    }
}
