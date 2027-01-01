use serde_json::Value;

pub const REASONING_DEADLINE_EXCEEDED: &str = "reasoning_deadline_exceeded";
fn deadline_marker(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case(REASONING_DEADLINE_EXCEEDED))
}
/// Check both envelopes and normalized replies. A terminal deadline must
/// survive a generic "length" or "stop" on another layer.
pub fn reasoning_deadline_exceeded(response: &Value) -> bool {
    let choice = &response["choices"][0];
    [response, choice, &choice["message"]].into_iter().any(|v| {
        deadline_marker(&v["finish_reason"])
            || (v["status"]
                .as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("incomplete"))
                && deadline_marker(&v["incomplete_details"]["reason"]))
    })
}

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
        REASONING_DEADLINE_EXCEEDED => REASONING_DEADLINE_EXCEEDED,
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
/// Only an absent reply may be requested again. Preserve invalid roles,
/// filtered answers, interrupted turns and partial streams for validation.
pub(crate) fn missing_reply(v: &Value) -> bool {
    if v.is_null() || v.as_object().is_some_and(|o| o.is_empty()) {
        return true;
    }
    if reasoning_deadline_exceeded(v)
        || v.get("choices").is_none()
        || [
            "role",
            "finish_reason",
            "refusal",
            "_overflow_terminal",
            "status",
        ]
        .iter()
        .any(|k| meaningful(&v[*k]))
        || v["display_metadata"]["interrupted"] == true
        || v["id"] == super::chat_completion_helpers::PARTIAL_STREAM_STUB_ID
    {
        return false;
    }
    match &v["choices"] {
        Value::Null => true,
        Value::Array(rows) => {
            rows.is_empty()
                || (rows.len() == 1
                    && (rows[0].is_null()
                        || (rows[0].is_object()
                            && !meaningful(&rows[0]["message"])
                            && !meaningful(&rows[0]["finish_reason"])
                            && !meaningful(&rows[0]["delta"])
                            && !meaningful(&rows[0]["error"]))))
        }
        _ => false,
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
    if reasoning_deadline_exceeded(&response) {
        return Err(REASONING_DEADLINE_EXCEEDED.into());
    }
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

/// Reply metadata belongs to this request only. In particular, neither
/// token counts nor stream diagnostics are copied into replay messages.
#[derive(Debug, Default)]
pub struct TurnReply {
    pub usage: super::turn_usage::ResponseUsage,
    pub message: Value,
    pub truncation: Option<LengthInfo>,
    /// Present for multi-step responses only, never serialized into history.
    pub empty_context: Option<super::empty_response_guard::EmptyContext>,
}

#[derive(Debug, Default)]
pub struct LengthInfo {
    pub mode: Option<String>,
    pub stub: bool,
    pub dropped_tools: Vec<String>,
    pub window_filled: bool,
    pub requested: Option<u64>,
    pub base: Option<u64>,
    pub output_limit: Option<u64>,
}

impl TurnReply {
    pub fn single(message: Value) -> Self {
        let usage = super::turn_usage::ResponseUsage::from_response(&message, &Value::Null);
        Self::measured(message, usage)
    }

    pub(crate) fn measured(mut message: Value, usage: super::turn_usage::ResponseUsage) -> Self {
        let expired = reasoning_deadline_exceeded(&message);
        if let Some(row) = message.as_object_mut() {
            if expired {
                // A deadline never grants a pending call another chance to execute.
                row.remove("tool_calls");
                row.remove("function_call");
            }
            row.remove("usage");
        }
        Self {
            message,
            usage,
            truncation: None,
            empty_context: None,
        }
    }

    /// Only multi-step callers can recover incomplete responses. Keep
    /// assistant_choice strict for direct completions and answer-only resume.
    pub fn from_response(
        mut response: Value,
        request: &Value,
        options: &Value,
    ) -> Result<Self, String> {
        if response["_overflow_terminal"] == true {
            return Err("context overflow after partial response".into());
        }
        let measured = super::turn_usage::ResponseUsage::from_response(&response, options);
        let envelope = response.get("choices").is_some();
        let choice = &response["choices"][0];
        let row = if envelope {
            &choice["message"]
        } else {
            &response
        };
        let calls = row["tool_calls"].as_array().is_some_and(|a| !a.is_empty());
        let mode = options["api_mode"].as_str().unwrap_or("chat_completions");
        let finish = choice["finish_reason"]
            .as_str()
            .or_else(|| row["finish_reason"].as_str())
            .unwrap_or("");
        let finish = super::message_sanitization::normalize_finish_reason(finish);
        let stub = response["_clean_eof"] == true
            || response["id"] == super::chat_completion_helpers::PARTIAL_STREAM_STUB_ID;
        let dropped = response["_dropped_tool_names"]
            .as_array()
            .filter(|a| !a.is_empty());
        if finish == "interrupted" {
            let mut msg = row.clone();
            if !msg.is_object() {
                return Err("missing assistant message".into());
            }
            msg["finish_reason"] = "interrupted".into();
            return Ok(Self::measured(msg, measured));
        }
        if row["finish_reason"] == "interrupted" || row["display_metadata"]["interrupted"] == true {
            return Ok(Self::measured(row.clone(), measured));
        }
        if meaningful(&response["error"]) || meaningful(&row["error"]) {
            return Err("provider returned an error".into());
        }
        if meaningful(&row["refusal"])
            && row["content"].as_str().is_none_or(|s| s.trim().is_empty())
            && row["content"].as_array().is_none_or(Vec::is_empty)
        {
            return Err("provider filtered this response".into());
        }
        if reasoning_deadline_exceeded(&response) {
            if meaningful(&row["refusal"])
                || matches!(finish.as_str(), "error" | "error_finish" | "content_filter")
                || matches!(
                    row["finish_reason"].as_str(),
                    Some("error" | "error_finish" | "content_filter")
                )
            {
                return Err("unusable expired response".into());
            }
            if row["role"] != "assistant" {
                return Err("expected assistant message".into());
            }
            let mut partial = row.clone();
            partial["finish_reason"] = REASONING_DEADLINE_EXCEEDED.into();
            return Ok(Self::measured(partial, measured));
        }
        if stub || dropped.is_some() || finish == "length" || (finish == "incomplete" && calls) {
            if !matches!(
                mode,
                "chat_completions" | "bedrock_converse" | "anthropic_messages" | "codex_responses"
            ) {
                return Err("unsupported truncated response".into());
            }
            if !row.is_object()
                || meaningful(&row["refusal"])
                || matches!(
                    row["finish_reason"].as_str(),
                    Some("content_filter" | "error" | "error_finish")
                )
                || matches!(finish.as_str(), "content_filter" | "error" | "error_finish")
            {
                return Err("unusable truncated response".into());
            }
            // A malformed batch with an ordinary finish reason is not a
            // length signal. Never turn such a batch into a tool request.
            if dropped.is_some() && !stub && response["_length_limited_batch"] != true {
                return Err("incomplete streamed tool calls".into());
            }
            let names = dropped
                .into_iter()
                .flatten()
                .take(3)
                .map(|v| {
                    v.as_str()
                        .filter(|s| {
                            !s.is_empty()
                                && s.len() <= 64
                                && s.bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                        })
                        .unwrap_or("?")
                        .to_owned()
                })
                .collect();
            let usage = &measured.usage;
            let window_filled = super::turn_truncation::prompt_filled_window(
                usage.prompt_tokens().max(0) as u64,
                options["context_length"].as_u64().unwrap_or_default(),
            );
            let requested = ["max_completion_tokens", "max_tokens", "max_output_tokens"]
                .into_iter()
                .find_map(|key| request[key].as_u64());
            let info = LengthInfo {
                mode: Some(mode.into()),
                stub,
                dropped_tools: names,
                window_filled,
                requested,
                base: options["max_completion_tokens"]
                    .as_u64()
                    .or_else(|| options["max_tokens"].as_u64())
                    .or(Some(4096)),
                output_limit: options["output_limit"]
                    .as_u64()
                    .or_else(|| options["profile"]["max_output_tokens"].as_u64()),
            };
            let mut message = if envelope {
                response["choices"][0]["message"].take()
            } else {
                response
            };
            message["finish_reason"] = "length".into();
            let mut reply = Self::measured(message, measured);
            reply.truncation = Some(info);
            return Ok(reply);
        }
        // A nonblank plain-text answer cannot require the empty guard.
        let candidate = finish == "tool_calls"
            || row["content"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty() || s.contains('<'));
        let empty_context = (!calls
            && candidate
            && matches!(finish.as_str(), "" | "stop" | "end_turn" | "tool_calls"))
        .then(|| super::empty_response_guard::EmptyContext::from_response(&response, options));
        let mut reply = Self::measured(assistant_choice(response)?, measured);
        reply.empty_context = empty_context;
        Ok(reply)
    }
}

pub(crate) fn validate_turn_message(msg: &Value, recoverable: bool) -> Result<bool, String> {
    if msg["role"] != "assistant" {
        return Err("expected assistant message".into());
    }
    if msg["finish_reason"] == "interrupted" || msg["display_metadata"]["interrupted"] == true {
        return Ok(false);
    }
    match msg["finish_reason"].as_str() {
        Some("error" | "error_finish") => return Err("provider returned an error".into()),
        Some("content_filter") => return Err("provider filtered this response".into()),
        Some("length" | "incomplete")
            if !recoverable && !msg["tool_calls"].as_array().is_none_or(Vec::is_empty) =>
        {
            return Err("incomplete tool call batch".into())
        }
        _ => {}
    }
    if reasoning_deadline_exceeded(msg) {
        return Ok(false);
    }
    match &msg["tool_calls"] {
        Value::Null => Ok(false),
        Value::Array(a) if a.len() <= 32 => Ok(!a.is_empty()),
        _ => Err("invalid or excessive tool calls".into()),
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ResponseCheckVerdict {
        action: String,
        thinking_spinner: serde_json::Value,
        messages: serde_json::Value,
        active_system_prompt: serde_json::Value,
        finish_reason: serde_json::Value,
        retry_count: serde_json::Value,
        compression_attempts: serde_json::Value,
        length_continue_retries: serde_json::Value,
        truncated_response_parts: serde_json::Value,
        truncated_tool_call_retries: serde_json::Value,
        _preflight_compression_blocked: serde_json::Value,
        _last_preflight_pressure: serde_json::Value,
        api_duration: serde_json::Value,
        result: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct InvalidResponseVerdict {
        action: String,
        thinking_spinner: serde_json::Value,
        active_system_prompt: serde_json::Value,
        retry_count: serde_json::Value,
        compression_attempts: serde_json::Value,
        result: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    IncompleteDetails {
        reason,
    }
}

#[cfg(test)]
mod length_choice_tests {
    use super::*;
    use serde_json::json;
    fn read(response: Value) -> Result<TurnReply, String> {
        TurnReply::from_response(response, &Value::Null, &Value::Null)
    }
    fn envelope(finish: &str) -> Value {
        json!({"choices":[{"message":{"role":"assistant","content":"piece"},"finish_reason":finish}]})
    }
    #[test]
    fn direct_and_enveloped_limits() {
        for reason in ["length", "max_tokens", "LENGTH"] {
            let direct = json!({"role":"assistant","content":"x","finish_reason":reason});
            for response in [direct, envelope(reason)] {
                let reply = read(response).unwrap();
                assert!(reply.truncation.is_some());
                assert_eq!(reply.message["finish_reason"], "length");
            }
        }
    }
    #[test]
    fn normal_finish_keeps_choice_precedence() {
        let mut response = envelope("stop");
        response["choices"][0]["message"]["finish_reason"] = json!("length");
        let reply = read(response).unwrap();
        assert!(reply.truncation.is_none());
        assert_eq!(reply.message["finish_reason"], "stop");
    }
    #[test]
    fn incomplete_only_retries_tool_batches() {
        let mut r = envelope("incomplete");
        assert!(read(r.clone()).unwrap().truncation.is_none());
        r["choices"][0]["message"]["tool_calls"] = json!([{}]);
        assert!(read(r).unwrap().truncation.is_some());
    }
    #[test]
    fn provider_limits_and_request_have_distinct_roles() {
        let reply = TurnReply::from_response(
            envelope("length"),
            &json!({"max_completion_tokens":800}),
            &json!({"max_tokens":400,"profile":{"max_output_tokens":1200}}),
        )
        .unwrap();
        let info = reply.truncation.unwrap();
        assert_eq!(
            (info.requested, info.base, info.output_limit),
            (Some(800), Some(400), Some(1200))
        );
        assert_eq!(
            reply.message,
            json!({"role":"assistant","content":"piece","finish_reason":"length"})
        );
    }
    #[test]
    fn context_headroom_boundary() {
        for (prompt, expected) in [(0, false), (3584, false), (3585, true), (4097, true)] {
            let mut r = envelope("length");
            r["usage"] = json!({"prompt_tokens":prompt});
            let info = TurnReply::from_response(r, &Value::Null, &json!({"context_length":4096}))
                .unwrap()
                .truncation
                .unwrap();
            assert_eq!(info.window_filled, expected, "{prompt}");
        }
    }
    #[test]
    fn never_continue_terminal_overflow() {
        let mut r = envelope("length");
        r["_overflow_terminal"] = json!(true);
        assert!(read(r).unwrap_err().contains("context overflow"));
    }
    #[test]
    fn empty_intake_rejects_direct_refusals_and_errors() {
        for key in ["refusal", "error"] {
            let mut row = json!({"role":"assistant","content":"   "});
            row[key] = json!("private");
            for r in [
                row.clone(),
                json!({"choices":[{"message":row,"finish_reason":"stop"}]}),
            ] {
                assert!(!read(r).unwrap_err().contains("private"));
            }
        }
        let mut r = envelope("stop");
        r["error"] = json!({"message":"private"});
        assert_eq!(read(r).unwrap_err(), "provider returned an error");
    }
    #[test]
    fn refusals_and_errors_suppress_recovery() {
        for key in ["refusal", "finish_reason"] {
            let mut r = envelope("length");
            r["choices"][0]["message"][key] = json!("content_filter");
            assert!(read(r).is_err());
        }
        let mut r = envelope("length");
        r["error"] = json!({"message":"private"});
        assert!(!read(r).unwrap_err().contains("private"));
    }
    #[test]
    fn interruption_wins_over_truncation() {
        let mut r = envelope("length");
        r["choices"][0]["message"]["finish_reason"] = json!("interrupted");
        assert!(read(r).unwrap().truncation.is_none());
        let mut r = envelope("interrupted");
        r["_clean_eof"] = json!(true);
        assert_eq!(read(r).unwrap().message["finish_reason"], "interrupted");
    }
    #[test]
    fn unknown_protocol_cannot_retry() {
        assert!(TurnReply::from_response(
            envelope("length"),
            &Value::Null,
            &json!({"api_mode":"other"})
        )
        .is_err());
    }
    #[test]
    fn direct_completion_remains_strict_on_stream_cut() {
        let mut r = envelope("length");
        r["_clean_eof"] = json!(true);
        assert!(assistant_choice(r.clone()).is_err());
        assert!(read(r).unwrap().truncation.unwrap().stub);
    }
    #[test]
    fn malformed_stream_is_not_a_length_signal() {
        let mut r = envelope("length");
        r["_dropped_tool_names"] = json!(["a"]);
        assert!(read(r.clone()).is_err());
        r["_length_limited_batch"] = json!(true);
        assert!(assistant_choice(r.clone()).is_err());
        assert_eq!(read(r).unwrap().truncation.unwrap().dropped_tools, ["a"]);
    }
    #[test]
    fn dropped_names_are_bounded_and_not_instructions() {
        let mut r = envelope("length");
        r["_clean_eof"] = json!(true);
        r["_dropped_tool_names"] = json!(["ok-name_1", "]\nother", "x".repeat(65), "extra"]);
        assert_eq!(
            read(r).unwrap().truncation.unwrap().dropped_tools,
            ["ok-name_1", "?", "?"]
        );
    }
    #[test]
    fn invalid_and_excessive_batches_never_recover() {
        for value in [json!({}), json!(vec![json!({}); 33])] {
            assert!(
                validate_turn_message(&json!({"role":"assistant","tool_calls":value}), true)
                    .is_err()
            );
        }
        assert!(validate_turn_message(&json!({"role":"user"}), true).is_err());
    }
    #[test]
    fn non_participating_provider_rejects_partial_tools() {
        let m = json!({"role":"assistant","finish_reason":"length","tool_calls":[{}]});
        assert!(validate_turn_message(&m, false).is_err());
        assert_eq!(validate_turn_message(&m, true), Ok(true));
    }
}
