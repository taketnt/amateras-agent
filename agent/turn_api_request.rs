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
    if compat.prompt_cache_key && !compat.unsupported_params.contains("prompt_cache_key") {
        super::transports::chat_completions::add_prompt_cache_key(&mut request, options, true);
    }
    if super::route_verdicts::streaming_disabled(options) && request["stream"] == true {
        request["stream"] = json!(false);
    }
    let extra = super::transports::chat_completions::openrouter_body(
        request["model"].as_str().unwrap_or_default(),
        options,
    );
    if let (Some(target), Value::Object(extra)) = (request.as_object_mut(), extra) {
        target.extend(extra)
    }
    super::wire_projection::project(&mut request, options);
    super::fast_mode::project(&mut request, options);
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
    prepare_request(history, tools, options, middleware).map(|(payload, _)| payload)
}

pub(crate) fn prepare_request(
    history: &[Value],
    tools: &[Value],
    options: &Value,
    middleware: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<(Value, usize), String> {
    let plan = assemble_api_request(history, tools, options);
    let repaired = plan.empty_messages_repaired;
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
    Ok((request, repaired))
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

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ApiRequestBuild {
        action: String,
        api_messages: serde_json::Value,
        _moa_prepared_request: serde_json::Value,
        tools_for_api: serde_json::Value,
        api_kwargs: serde_json::Value,
        _original_api_kwargs: serde_json::Value,
        _llm_middleware_trace: serde_json::Value,
    }
}

crate::native::failure::named! {
    RequestDeferred: ["Exception"],
}

crate::native::inputs::fields! {
    ApiKwargs {
        input,
        messages,
    }
    Payload {
        extra_body,
    }
}

crate::native::inputs::assign! {
    ApiKwargs {
        set_moa_prepared_request ["_moa_prepared_request"],
    }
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

#[cfg(test)]
mod cache_request_tests {
    use super::*;

    #[test]
    fn splits_user_prefix_after_retry_and_before_middleware() {
        let opt = json!({"model":"anthropic/claude","base_url":"https://openrouter.ai/api/v1","retry_hint":"!","stable_user_prefixes":["fixed ","fixed prefix"],"config":{"prompt_caching":{"cache_ttl":"1h"}}});
        let history = [json!({"role":"user","content":"fixed prefix: body"})];
        build_request_payload(&history, &[], &opt, |req| {
            let parts = &req["messages"][0]["content"];
            assert_eq!(parts[0]["text"], "fixed prefix");
            assert_eq!(parts[0]["cache_control"]["ttl"], "1h");
            assert_eq!(parts[1]["text"], ": body!");
            assert!(parts[1].get("cache_control").is_none());
            Ok(())
        })
        .unwrap();
        assert!(history[0]["content"].is_string());
    }

    #[test]
    fn cache_replanning_is_idempotent() {
        let opts = json!({"provider":"anthropic","base_url":"https://api.anthropic.com","model":"claude","api_mode":"anthropic_messages","static_system_prefix":"static"});
        let first = build_api_request(
            &[
                json!({"role":"system","content":"static suffix"}),
                json!({"role":"user","content":"hello"}),
            ],
            &[json!({"type":"function","function":{"name":"lookup"}})],
            &opts,
        )
        .unwrap();
        let next = build_api_request(
            first["messages"].as_array().unwrap(),
            first["tools"].as_array().unwrap(),
            &opts,
        )
        .unwrap();
        assert_eq!(first, next);
        assert_eq!(next["tools"][0]["cache_control"]["type"], "ephemeral");
    }

    #[test]
    fn switching_routes_removes_stale_markers_before_middleware() {
        let rows = [
            json!({"role":"system","content":[{"type":"text","text":"rules","cache_control":{"type":"ephemeral"}}]}),
            json!({"role":"user","content":"hello","cache_control":{"type":"ephemeral"}}),
        ];
        let tools = [
            json!({"type":"function","function":{"name":"lookup"},"cache_control":{"type":"ephemeral"}}),
        ];
        build_request_payload(
            &rows,
            &tools,
            &json!({"provider":"openai","model":"gpt-5"}),
            |req| {
                assert!(!req.to_string().contains("cache_control"));
                assert_eq!(req["messages"][0]["content"], "rules");
                Ok(())
            },
        )
        .unwrap();
        assert!(rows[0].to_string().contains("cache_control"));
        assert!(tools[0].get("cache_control").is_some());
    }

    #[test]
    fn scoped_key_uses_static_prefix_only() {
        let request = |id: &str, query: &str| {
            build_api_request(
                &[
                    json!({"role":"system","content":"rules"}),
                    json!({"role":"user","content":query}),
                ],
                &[],
                &json!({"supports_prompt_cache_key":true,"session_id":id}),
            )
            .unwrap()
        };
        let a = request("one", "first");
        assert!(a["prompt_cache_key"]
            .as_str()
            .unwrap_or_default()
            .starts_with("pck_"));
        assert_eq!(
            a["prompt_cache_key"],
            request("one", "second")["prompt_cache_key"]
        );
        assert_ne!(
            a["prompt_cache_key"],
            request("two", "first")["prompt_cache_key"]
        );
    }
}

#[cfg(test)]
mod wire_sequence_tests {
    use super::*;
    #[test]
    fn repairs_empty_turns_before_middleware() {
        let rows = [
            json!({"role":"unexpected","content":"discard"}),
            json!({"role":"assistant","content":" ","tool_calls":[]}),
            json!({"role":"user","content":"next"}),
        ];
        build_request_payload(&rows, &[], &json!({"model":"local"}), |request| {
            let sent = &request["messages"];
            assert_eq!(sent.as_array().unwrap().len(), 2);
            assert_eq!(
                sent[0]["content"],
                crate::agent::agent_runtime_helpers_placeholders::INTERRUPTED_PLACEHOLDER
            );
            assert!(sent[0].get("tool_calls").is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(rows[1]["tool_calls"], json!([]));
    }
    #[test]
    fn separates_repeated_ids_before_projection() {
        let rows = [
            json!({"role":"assistant","_tool_call_uids":{"same":["uid1","uid2"]},"tool_calls":[{"id":"same","function":{"name":"lookup","arguments":"{}"}},{"id":"same","function":{"name":"lookup","arguments":"{}"}}]}),
            json!({"role":"tool","tool_call_id":"same","_tool_call_uid":"uid2","content":"two"}),
            json!({"role":"tool","tool_call_id":"same","_tool_call_uid":"uid1","content":"one"}),
        ];
        let req = build_api_request(&rows, &[json!({})], &json!({"model":"local"})).unwrap();
        let sent = &req["messages"];
        assert_ne!(
            sent[0]["tool_calls"][0]["id"],
            sent[0]["tool_calls"][1]["id"]
        );
        assert_eq!(sent[1]["tool_call_id"], sent[0]["tool_calls"][1]["id"]);
        assert_eq!(sent[2]["tool_call_id"], sent[0]["tool_calls"][0]["id"]);
        assert!(!req.to_string().contains("_tool_call_uid"));
        assert_eq!(rows[0]["tool_calls"][1]["id"], "same");
    }
}

#[cfg(test)]
mod repair_diagnostic_tests {
    use super::*;
    #[test]
    fn exact_count_is_not_in_payload_or_history() {
        let rows = [
            json!({"role":"assistant","content":null}),
            json!({"role":"user","content":" "}),
            json!({"role":"assistant","content":""}),
        ];
        let original = rows.clone();
        let (payload, healed) = prepare_request(&rows, &[], &Value::Null, |req| {
            assert!(req.get("empty_messages_repaired").is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(healed, 2);
        assert_eq!(rows, original);
        assert_eq!(payload["messages"][2]["content"], "");
        assert_eq!(
            payload,
            build_api_request(&rows, &[], &Value::Null).unwrap()
        );
    }
    #[test]
    fn existing_placeholder_is_not_another_repair() {
        let rows = [
            json!({"role":"assistant","content":crate::agent::agent_runtime_helpers_placeholders::INTERRUPTED_PLACEHOLDER}),
            json!({"role":"user","content":"q"}),
        ];
        let (_, count) = prepare_request(&rows, &[], &Value::Null, |_| Ok(())).unwrap();
        assert_eq!(count, 0);
    }
    #[test]
    fn missing_result_and_bad_arguments_are_not_empty_turns() {
        let rows = [
            json!({"role":"assistant","tool_calls":[{"id":"c","function":{"name":"f","arguments":"{"}}]}),
            json!({"role":"user","content":"next"}),
        ];
        let (_, count) = prepare_request(&rows, &[json!({})], &Value::Null, |_| Ok(())).unwrap();
        assert_eq!(count, 0);
    }
    #[test]
    fn rejected_request_never_returns_a_send_count() {
        let rows = [
            json!({"role":"user","content":""}),
            json!({"role":"assistant","content":"a"}),
        ];
        assert_eq!(
            prepare_request(&rows, &[], &Value::Null, |_| Err("blocked".into())).unwrap_err(),
            "blocked"
        );
    }
}
