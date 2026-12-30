use super::{
    api_request_hooks::is_sensitive_hook_key,
    chat_completion_helpers::estimate_request_context_tokens,
    request_compat::{apply_stream_policy, resolve_request_compat},
    turn_request_assembly::{assemble_api_request, AssembledRequest},
};
use serde_json::{json, Value};

pub fn build_planned_kwargs(plan: AssembledRequest, options: &Value) -> Value {
    let compat = resolve_request_compat(options);
    let mut messages = plan.api_messages;
    if compat.system_role == "developer" {
        for row in &mut messages {
            if row["role"] == "system" {
                row["role"] = json!("developer");
            }
        }
    }
    let mut request = json!({"messages":messages,"tools":plan.tools_for_api});
    for key in [
        "model",
        "temperature",
        "top_p",
        "stop",
        "seed",
        "tool_choice",
        "parallel_tool_calls",
        "stream",
        "response_format",
        "reasoning_effort",
        "frequency_penalty",
        "presence_penalty",
    ] {
        if !options[key].is_null() {
            request[key] = options[key].clone();
        }
    }
    if let Some(n) = options["max_completion_tokens"]
        .as_u64()
        .or_else(|| options["max_tokens"].as_u64())
    {
        let default = if options["max_completion_tokens"].is_u64() {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        request[compat.max_tokens_param.as_deref().unwrap_or(default)] = json!(n);
    }
    if compat.prompt_cache_key && options["prompt_cache_key"].is_string() {
        request["prompt_cache_key"] = options["prompt_cache_key"].clone();
    }
    if let Some(map) = request.as_object_mut() {
        map.retain(|key, _| !compat.unsupported_params.contains(key));
    }
    if request["stream"] == true {
        apply_stream_policy(&mut request, options);
    }
    request
}

pub fn deferred_request_fits(payload: &Value, pressure: usize, context_length: usize) -> bool {
    let Some(mut body) = payload.as_object().cloned() else {
        return false;
    };
    if let Some(Value::Object(extra)) = body.remove("extra_body") {
        body.extend(extra);
    }
    let input = [
        "messages",
        "input",
        "instructions",
        "system",
        "tools",
        "toolConfig",
    ]
    .iter()
    .filter_map(|k| body.get(*k).cloned())
    .collect();
    let wire = estimate_request_context_tokens(&Value::Array(input));
    let reserve = ["max_tokens", "max_completion_tokens", "max_output_tokens"]
        .iter()
        .filter_map(|k| body.get(*k).and_then(Value::as_u64))
        .max()
        .unwrap_or_default() as usize;
    wire > 0
        && wire
            .max(pressure)
            .checked_add(reserve)
            .is_some_and(|n| n <= context_length)
}

pub fn validate_payload(request: &Value) -> Result<(), String> {
    let body = request.as_object().ok_or("invalid request body")?;
    if body.keys().any(|k| {
        is_sensitive_hook_key(k)
            || matches!(
                k.as_str(),
                "headers" | "extra_headers" | "http_client" | "base_url" | "extra_body"
            )
    }) {
        return Err("unexpected transport field".into());
    }
    let rows = request["messages"]
        .as_array()
        .ok_or("expected messages array")?;
    if rows
        .iter()
        .any(|m| m["role"].as_str().is_none_or(|s| s.trim().is_empty()))
    {
        return Err("missing message role".into());
    }
    if request.get("tools").is_some_and(|v| !v.is_array()) {
        return Err("expected tools array".into());
    }
    if request
        .get("model")
        .is_some_and(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
    {
        return Err("invalid model".into());
    }
    Ok(())
}

pub fn build_request_payload(
    history: &[Value],
    tools: &[Value],
    options: &Value,
    middleware: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<Value, String> {
    let plan = assemble_api_request(history, tools, options);
    let pressure = plan.request_pressure_tokens;
    let mut request = build_planned_kwargs(plan, options);
    middleware(&mut request)?;
    validate_payload(&request)?;
    if !options.is_null() {
        super::message_sanitization::sanitize_outbound_kwargs(
            &mut request,
            options["force_ascii"] == true,
        );
    }
    if options["deferred"] == true
        && !deferred_request_fits(
            &request,
            pressure,
            options["context_length"].as_u64().unwrap_or_default() as usize,
        )
    {
        return Err("RequestDeferred".into());
    }
    Ok(request)
}

pub fn build_api_request(
    history: &[Value],
    tools: &[Value],
    options: &Value,
) -> Result<Value, String> {
    build_request_payload(history, tools, options, |_| Ok(()))
}

#[derive(Debug, Default)]
pub struct ApiAttempt {
    pub retry_count: usize,
    pub api_call_count: usize,
    pub iteration_budget_charged: bool,
    pub failed: bool,
}
pub fn refund_unsent_api_attempt(state: &mut ApiAttempt, refund: impl FnOnce()) {
    if state.retry_count != 0 {
        return;
    }
    state.api_call_count = state.api_call_count.saturating_sub(1);
    if std::mem::take(&mut state.iteration_budget_charged) {
        refund();
    }
}
pub fn handle_refused_api_attempt(
    state: &mut ApiAttempt,
    error: &str,
    history: &mut [Value],
    user_index: usize,
    refund: impl FnOnce(),
) {
    if error == "SdkMiddlewareError" {
        state.failed = true;
    }
    if error == "RequestBlocked" && state.api_call_count <= 1 && state.retry_count == 0 {
        if let Some(row) = history.get_mut(user_index).filter(|m| m["role"] == "user") {
            *row = json!({"role":"user","content":"[withheld]"});
        }
    }
    refund_unsent_api_attempt(state, refund);
}

#[cfg(test)]
mod outgoing_history_tests {
    use super::*;

    #[test]
    fn text_route_never_sends_image_or_replay_copies() {
        let original = json!({"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/png;base64,YWJj"}},{"type":"text","text":" hello "}],"api_content":"YWJj","anthropic_content_blocks":[{"type":"image","source":"YWJj"}]});
        let out = build_api_request(
            std::slice::from_ref(&original),
            &[],
            &json!({"model":"text","supports_vision":false}),
        )
        .unwrap();
        assert!(!out.to_string().contains("YWJj"));
        assert!(out["messages"][0]["content"]
            .as_str()
            .unwrap()
            .ends_with("hello"));
        assert!(original["content"].is_array());
    }

    #[test]
    fn route_switch_drops_stale_carriers_before_middleware() {
        let history = [
            json!({"role":"assistant","content":"ok","old_blob":"private",
            "reasoning_details":[{"type":"amateras.native_assistant","old_blob":"private"},{"type":"reasoning.text","text":"summary"}],
            "extra_content":{"google":{"thought_signature":"private"}},
            "tool_calls":[{"id":"a","function":{"name":"x","arguments":"{}","thought_signature":"private"}}]}),
        ];
        let result = build_request_payload(
            &history,
            &[json!({"type":"function"})],
            &json!({"model":"other"}),
            |wire| {
                assert!(!wire.to_string().contains("private"));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            result["messages"][0]["reasoning_details"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(history[0]["old_blob"], "private");
    }
}

#[cfg(test)]
mod history_repair_tests {
    use super::*;

    #[test]
    fn repairs_before_projection_without_modifying_history() {
        let history = [
            json!({"role":"assistant","tool_calls":[{"id":"item","call_id":"call","function":{"name":"lookup","arguments":"{bad"}}]}),
            json!({"role":"tool","tool_call_id":"call","content":"answer"}),
        ];
        let request = build_api_request(
            &history,
            &[json!({"type":"function"})],
            &json!({"model":"local"}),
        )
        .unwrap();
        let rows = request["messages"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["tool_calls"][0]["function"]["arguments"], "{}");
        assert_eq!(rows[0]["tool_calls"][0]["id"], rows[1]["tool_call_id"]);
        assert!(rows[1]["content"].as_str().unwrap().ends_with("\nanswer"));
        assert_eq!(history[0]["tool_calls"][0]["function"]["arguments"], "{bad");
    }

    #[test]
    fn repairs_before_converting_tool_history_to_text() {
        let history = [
            json!({"role":"assistant","tool_calls":[{"id":"a","function":{"name":"lookup","arguments":"broken input"}}]}),
        ];
        let request = build_api_request(&history, &[], &Value::Null).unwrap();
        assert!(!request.to_string().contains("broken input"));
        assert!(request["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("corrupted"));
    }
}
