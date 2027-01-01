//! Explicit, local plugin callbacks scoped to a single auxiliary attempt.
use super::auxiliary_call_outcome::{error_class, is_cancellation};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

pub const PRE_AUXILIARY_CALL: &str = "pre_auxiliary_call";
pub const POST_AUXILIARY_CALL: &str = "post_auxiliary_call";

pub trait HookSink {
    fn subscribed(&self, name: &str) -> bool;
    /// Apply the host's content redaction policy before giving any payload to a plugin.
    fn redact(&self, value: &Value) -> Value;
    fn emit(&self, name: &str, payload: &Value) -> Result<(), String>;
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn system_prompt<'a>(messages: &'a [Value], kwargs: &'a Value) -> &'a str {
    kwargs["system"]
        .as_str()
        .or_else(|| {
            messages
                .iter()
                .find(|m| m["role"] == "developer")
                .and_then(|m| m["content"].as_str())
        })
        .or_else(|| kwargs["instructions"].as_str())
        .or_else(|| {
            messages
                .first()
                .filter(|m| m["role"] == "system")
                .and_then(|m| m["content"].as_str())
        })
        .unwrap_or_default()
}

fn usage_summary(usage: &Value) -> Value {
    if usage.as_object().is_none_or(|v| v.is_empty()) {
        return Value::Null;
    }
    let prompt = usage["prompt_tokens"]
        .as_u64()
        .or_else(|| usage["input_tokens"].as_u64())
        .unwrap_or(0);
    let completion = usage["completion_tokens"]
        .as_u64()
        .or_else(|| usage["output_tokens"].as_u64())
        .unwrap_or(0);
    let total = usage["total_tokens"]
        .as_u64()
        .unwrap_or_else(|| prompt.saturating_add(completion));
    json!({"prompt_tokens":prompt,"completion_tokens":completion,"total_tokens":total,
        "cache_read_tokens":usage["prompt_tokens_details"]["cached_tokens"].as_u64()
            .or_else(||usage["cache_read_input_tokens"].as_u64()).unwrap_or(0),
        "cache_write_tokens":usage["cache_creation_input_tokens"].as_u64().unwrap_or(0),
        "reasoning_tokens":usage["completion_tokens_details"]["reasoning_tokens"].as_u64().unwrap_or(0)})
}

fn strip_secrets(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.retain(|k, _| {
                !matches!(
                    k.to_ascii_lowercase().replace('-', "_").as_str(),
                    "headers"
                        | "extra_headers"
                        | "authorization"
                        | "proxy_authorization"
                        | "api_key"
                        | "x_api_key"
                        | "password"
                        | "bearer_token"
                        | "access_token"
                        | "refresh_token"
                        | "client_secret"
                        | "cookie"
                        | "set_cookie"
                )
            });
            for item in map.values_mut() {
                strip_secrets(item);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_secrets(item);
            }
        }
        _ => {}
    }
}

fn fire(sink: &dyn HookSink, name: &str, mut payload: Value) {
    strip_secrets(&mut payload);
    let _ = sink.emit(name, &sink.redact(&payload));
}

pub struct AuxCallHooks<'a> {
    sink: &'a dyn HookSink,
    base: Value,
    started: f64,
}

pub fn start_aux_call_hooks<'a>(
    sink: &'a dyn HookSink,
    metadata: &Value,
    kwargs: &Value,
) -> Option<AuxCallHooks<'a>> {
    let pre = sink.subscribed(PRE_AUXILIARY_CALL);
    if !pre && !sink.subscribed(POST_AUXILIARY_CALL) {
        return None;
    }
    let messages = kwargs["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| array(&kwargs["input"]));
    let started = now();
    let retries = metadata["retry_count"].as_u64().unwrap_or(0);
    let mut base = json!({"retry_count":retries,"api_call_count":retries.saturating_add(1),
        "streaming":metadata["streaming"].as_bool().unwrap_or(kwargs["stream"]==true),
        "started_at":started,"message_count":messages.len(),
        "base_url":super::auxiliary_health::normalize_route_base_url(text(&metadata["base_url"]))});
    for k in [
        "session_id",
        "task_id",
        "turn_id",
        "platform",
        "aux_task",
        "api_request_id",
        "model",
        "provider",
        "api_mode",
    ] {
        base[k] = json!(text(&metadata[k]));
    }
    if !text(&metadata["plugin_id"]).is_empty() {
        base["plugin_id"] = json!(text(&metadata["plugin_id"]));
    }
    if pre {
        let mut body = kwargs.clone();
        if let Some(map) = body.as_object_mut() {
            map.remove("timeout");
            map.remove("http_client");
        }
        let chars = messages
            .iter()
            .map(|m| match &m["content"] {
                Value::String(s) => s.chars().count(),
                Value::Null => 0,
                other => other.to_string().chars().count(),
            })
            .sum::<usize>();
        let mut p = base.clone();
        p["request_messages"] = json!(messages);
        p["system_prompt"] = json!(system_prompt(messages, kwargs));
        p["tool_count"] = json!(array(&kwargs["tools"]).len());
        p["approx_input_tokens"] = json!(chars / 4);
        p["request_char_count"] = json!(chars);
        p["max_tokens"] = json!(kwargs["max_tokens"]
            .as_u64()
            .or_else(|| kwargs["max_completion_tokens"].as_u64()));
        p["request"] = json!({"method":"POST","body":body});
        fire(sink, PRE_AUXILIARY_CALL, p);
    }
    Some(AuxCallHooks {
        sink,
        base,
        started,
    })
}

pub fn finish_aux_call_hooks(hooks: Option<AuxCallHooks<'_>>, result: Result<&Value, &Value>) {
    let Some(h) = hooks else {
        return;
    };
    if !h.sink.subscribed(POST_AUXILIARY_CALL) {
        return;
    }
    let mut p = h.base;
    let end = now();
    p["ended_at"] = json!(end);
    p["api_duration"] = json!((end - h.started).max(0.));
    for k in [
        "error",
        "error_type",
        "finish_reason",
        "response_model",
        "usage",
        "response",
    ] {
        p[k] = Value::Null;
    }
    p["assistant_content_chars"] = json!(0);
    p["assistant_tool_call_count"] = json!(0);
    p["error_class"] = json!("none");
    match result {
        Err(e) => {
            let kind = e["type"].as_str().unwrap_or("Error");
            let msg = e["message"].as_str().or_else(|| e.as_str()).unwrap_or("");
            p["error_type"] = json!(kind);
            p["error"] = json!(format!("{kind}: {msg}")
                .chars()
                .take(2000)
                .collect::<String>());
            if is_cancellation(e) {
                p["outcome"] = json!("cancelled");
            } else {
                p["outcome"] = json!("failed");
                p["error_class"] =
                    json!(error_class(e, text(&p["provider"]), text(&p["model"]), end));
            }
        }
        Ok(response) => {
            p["outcome"] = json!("success");
            if p["streaming"] != true {
                let choice = &response["choices"][0];
                let message = &choice["message"];
                let calls = array(&message["tool_calls"]);
                p["finish_reason"] = choice["finish_reason"].clone();
                p["response_model"] = response["model"].clone();
                p["usage"] = usage_summary(&response["usage"]);
                p["assistant_content_chars"] = json!(text(&message["content"]).chars().count());
                p["assistant_tool_call_count"] = json!(calls.len());
                p["response"] = json!({"model":response["model"],"finish_reason":choice["finish_reason"],
                    "assistant_message":{"role":message["role"].as_str().unwrap_or("assistant"),
                        "content":message["content"],"tool_calls":calls},"usage":p["usage"]});
            }
        }
    }
    fire(h.sink, POST_AUXILIARY_CALL, p);
}

pub fn run_with_aux_hooks(
    sink: &dyn HookSink,
    metadata: &Value,
    kwargs: &Value,
    call: impl FnOnce() -> Result<Value, Value>,
) -> Result<Value, Value> {
    let hooks = start_aux_call_hooks(sink, metadata, kwargs);
    let result = call();
    finish_aux_call_hooks(hooks, result.as_ref());
    result
}

pub async fn arun_with_aux_hooks(
    sink: &dyn HookSink,
    metadata: &Value,
    kwargs: &Value,
    call: impl std::future::Future<Output = Result<Value, Value>>,
) -> Result<Value, Value> {
    let hooks = start_aux_call_hooks(sink, metadata, kwargs);
    let result = call.await;
    finish_aux_call_hooks(hooks, result.as_ref());
    result
}

pub fn begin_loop_aux_attempt<'a>(
    slot: &mut Option<AuxCallHooks<'a>>,
    sink: &'a dyn HookSink,
    metadata: &Value,
    kwargs: &Value,
    request_id: &str,
) -> bool {
    if text(&metadata["aux_task"]).is_empty() {
        return false;
    }
    finish_aux_call_hooks(
        slot.take(),
        Err(&json!({"type":"ConnectionError","message":"attempt ended without a response"})),
    );
    let mut meta = metadata.clone();
    meta["api_request_id"] = json!(request_id);
    meta["streaming"] = json!(false);
    *slot = start_aux_call_hooks(sink, &meta, kwargs);
    true
}

pub fn end_loop_aux_attempt(slot: &mut Option<AuxCallHooks<'_>>, result: Result<&Value, &Value>) {
    finish_aux_call_hooks(slot.take(), result);
}

crate::native::inputs::fields! {
    Kwargs {
        instructions,
        max_completion_tokens,
        max_tokens,
        messages,
        system,
        tools || [],
    }
    Metadata {
        plugin_id,
        retry_count || 0,
    }
    Payload {
        aux_task,
        usage,
    }
    Response {
        choices,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Choice {
        finish_reason,
        message,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Context {
        provider,
    }
}

crate::native::inputs::required! {
    First {
        content,
    }
    Kwargs {
        instructions,
        system,
    }
    Metadata {
        plugin_id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Kwargs {
        max_tokens_or_max_completion_tokens ["max_tokens", "max_completion_tokens"],
        messages_or_input ["messages", "input"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Base {
        model,
        provider,
    }
    First {
        content,
        role,
    }
    Metadata {
        api_request_id || "",
    }
}

crate::native::inputs::edits! {
    Context {
        pop_route_class remove ["route_class"] => null,
    }
    Kw {
        pop_client remove ["client"] => null,
    }
    Summary {
        pop_raw_usage remove ["raw_usage"] => null,
    }
}

crate::native::inputs::assign! {
    Base {
        set_plugin_id ["plugin_id"],
    }
    Context {
        set_local_model ["local_model"],
        set_route_class ["route_class"],
    }
    Ident {
        set_platform ["platform"],
        set_session_id ["session_id"],
        set_task_id ["task_id"],
        set_turn_id ["turn_id"],
    }
    Summary {
        set_prompt_tokens ["prompt_tokens"],
        set_total_tokens ["total_tokens"],
    }
}

crate::native::inputs::checks! {
    First {
        role_is_system ["role"] eq => "system",
    }
    Metadata {
        has_plugin_id ["plugin_id"] truthy,
    }
}
