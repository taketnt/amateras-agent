use serde_json::Value;
pub fn codex_finish_reason(response: &Value, has_calls: bool) -> &'static str {
    let field = |v: &Value| v.as_str().unwrap_or_default().trim().to_ascii_lowercase();
    if field(&response["status"]) != "incomplete" {
        return "stop";
    }
    match field(&response["incomplete_details"]["reason"]).as_str() {
        "max_output_tokens" | "length" => {
            if has_calls {
                "length"
            } else {
                "incomplete"
            }
        }
        "content_filter" => "content_filter",
        _ => "stop",
    }
}
fn meaningful(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        _ => true,
    }
}
pub fn blank_stop(msg: &Value) -> bool {
    let data = &msg["provider_data"];
    msg["finish_reason"] == "stop"
        && !meaningful(&msg["tool_calls"])
        && !meaningful(&msg["reasoning"])
        && !data
            .as_object()
            .map(|m| m.values().any(meaningful))
            .unwrap_or_else(|| meaningful(data))
        && (msg["content"].is_null()
            || msg["content"].as_str().is_some_and(|s| s.trim().is_empty()))
}
/// Keep the choice-level finish reason when receiving an OpenAI-style envelope.
pub fn assistant_choice(response: Value) -> Result<Value, String> {
    if response.get("choices").is_none() {
        return Ok(response);
    }
    if response["_dropped_tool_names"]
        .as_array()
        .is_some_and(|a| !a.is_empty())
    {
        return Err("incomplete streamed tool calls".into());
    }
    if response["_clean_eof"] == true
        || response["id"] == super::chat_completion_helpers::PARTIAL_STREAM_STUB_ID
    {
        return Err("stream ended before completion".into());
    }
    let choice = &response["choices"][0];
    let mut msg = choice["message"].clone();
    if !msg.is_object() {
        return Err("missing assistant message".into());
    }
    if let Some(reason) = choice["finish_reason"].as_str() {
        if msg["finish_reason"] != "interrupted" {
            msg["finish_reason"] = reason.into()
        }
    }
    if msg["refusal"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty())
        && msg["content"].as_str().is_none_or(|s| s.trim().is_empty())
        && msg["content"].as_array().is_none_or(Vec::is_empty)
        && msg["tool_calls"].as_array().is_none_or(Vec::is_empty)
    {
        msg["content"] = msg["refusal"].clone();
        if msg["finish_reason"].is_null() || msg["finish_reason"] == "stop" {
            msg["finish_reason"] = "content_filter".into();
        }
    }
    Ok(msg)
}

pub fn invalid_batch_arguments(calls: &[Value]) -> bool {
    calls.iter().any(|call| {
        !call["function"]["arguments"].as_str().is_some_and(|raw| {
            serde_json::from_str::<Value>(raw).is_ok_and(|args| args.is_object())
        })
    })
}
