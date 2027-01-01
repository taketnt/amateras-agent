use serde_json::{json, Value};

pub fn is_sensitive_hook_key(key: &str) -> bool {
    let name = key.to_lowercase().replace('-', "_");
    matches!(
        name.as_str(),
        "api_key"
            | "authorization"
            | "proxy_authorization"
            | "cookie"
            | "set_cookie"
            | "access_token"
            | "refresh_token"
            | "client_secret"
            | "password"
            | "token"
            | "credentials"
    ) || name.ends_with("_api_key")
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Object(_) => "dict",
        Value::Array(_) => "list",
        Value::String(_) => "str",
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        _ => "int",
    }
}

fn bounded(v: &Value, depth: usize, len: usize, cap: usize) -> Value {
    if depth > 8 {
        return json!(format!("<{} depth limit>", kind(v)));
    }
    let recurse = |x: &Value| bounded(x, depth + 1, len, cap);
    match v {
        Value::Object(map) => {
            let mut out = json!({});
            for (k, val) in map.iter().take(cap) {
                out[k.as_str()] = if is_sensitive_hook_key(k) {
                    json!("<redacted>")
                } else {
                    recurse(val)
                };
            }
            if map.len() > cap {
                out["_truncated_items"] = json!(map.len() - cap)
            }
            out
        }
        Value::Array(a) => {
            let mut out: Vec<_> = a.iter().take(cap).map(recurse).collect();
            if a.len() > cap {
                out.push(json!({"_truncated_items":a.len()-cap}));
            }
            Value::Array(out)
        }
        Value::String(s) if s.chars().count() > len => json!(format!(
            "{}...[truncated {} chars]",
            s.chars().take(len).collect::<String>(),
            s.chars().count() - len
        )),
        _ => v.clone(),
    }
}

pub fn sanitize_hook_payload(v: &Value) -> Value {
    let limit = std::env::var("AMATERAS_PLUGIN_PAYLOAD_MAX_CHARS")
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(50000)
        .max(1000) as usize;
    let mut encoded = String::new();
    for (len, cap) in [(8000, 200), (1000, 50)] {
        let payload = bounded(v, 0, len, cap);
        encoded = payload.to_string();
        if encoded.chars().count() <= limit {
            return payload;
        }
    }
    json!({"_truncated":true,"original_type":kind(v),"preview":encoded.chars().take(limit).collect::<String>()})
}

pub fn api_request_payload_for_hook(kwargs: &Value) -> Value {
    let mut body = kwargs.as_object().cloned().unwrap_or_default();
    body.remove("timeout");
    body.remove("http_client");
    sanitize_hook_payload(&json!({"method":"POST","body":body}))
}

pub fn usage_summary_for_api_request_hook(response: &Value) -> Value {
    let Some(mut usage) = response["usage"]
        .as_object()
        .filter(|v| !v.is_empty())
        .cloned()
    else {
        return Value::Null;
    };
    usage.remove("raw_usage");
    let count = |key: &str| usage.get(key).and_then(Value::as_u64);
    let input = count("input_tokens")
        .or_else(|| count("prompt_tokens"))
        .unwrap_or_default();
    let output = count("output_tokens")
        .or_else(|| count("completion_tokens"))
        .unwrap_or_default();
    let prompt = count("prompt_tokens").unwrap_or_else(|| {
        input
            .saturating_add(count("cache_read_input_tokens").unwrap_or_default())
            .saturating_add(count("cache_creation_input_tokens").unwrap_or_default())
    });
    let total = count("total_tokens").unwrap_or_else(|| prompt.saturating_add(output));
    for (k, v) in [
        ("input_tokens", input),
        ("output_tokens", output),
        ("prompt_tokens", prompt),
        ("total_tokens", total),
    ] {
        usage.insert(k.into(), json!(v));
    }
    Value::Object(usage)
}

pub fn api_response_payload_for_hook(
    response: &Value,
    assistant: &Value,
    finish_reason: Option<&str>,
) -> Value {
    sanitize_hook_payload(
        &json!({"model":response["model"],"upstream_provider":response["provider"],"finish_reason":finish_reason,
    "assistant_message":{"role":assistant["role"].as_str().unwrap_or("assistant"),"content":assistant["content"],"tool_calls":assistant["tool_calls"].as_array().map(Vec::as_slice).unwrap_or_default()},
    "usage":usage_summary_for_api_request_hook(response)}),
    )
}

/// Attach the known error name without exposing the original source chain.
pub fn invoke_named_error_hook<E: crate::native::failure::NamedFailure>(
    meta: &Value,
    request: &Value,
    error: &E,
    redact: impl Fn(&str) -> String,
    hook: impl FnOnce(&str, Value),
) {
    invoke_api_request_error_hook(
        meta,
        request,
        E::KIND.name,
        &redact(&error.to_string()),
        hook,
    )
}

pub fn invoke_api_request_error_hook(
    meta: &Value,
    request: &Value,
    error_type: &str,
    message: &str,
    hook: impl FnOnce(&str, Value),
) {
    let mut payload = json!({"error":{"type":error_type,"message":message},"request":api_request_payload_for_hook(request)});
    for key in [
        "task_id",
        "turn_id",
        "api_request_id",
        "session_id",
        "platform",
        "model",
        "provider",
        "api_mode",
        "api_call_count",
        "started_at",
        "ended_at",
        "status_code",
        "retry_count",
        "max_retries",
        "retryable",
        "reason",
    ] {
        if let Some(v) = meta.get(key) {
            payload[key] = v.clone();
        }
    }
    if let (Some(start), Some(end)) = (meta["started_at"].as_f64(), meta["ended_at"].as_f64()) {
        payload["api_duration"] = json!(end - start);
    }
    hook("api_request_error", sanitize_hook_payload(&payload))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_PLUGIN_PAYLOAD_MAX_CHARS",
        InputType::Integer,
        Some("50000"),
    )]
};

crate::native::inputs::edits! {
    Summary {
        pop_raw_usage remove ["raw_usage"] => null,
    }
}

crate::native::inputs::assign! {
    Out {
        set_truncated_items ["_truncated_items"],
    }
    Summary {
        set_prompt_tokens ["prompt_tokens"],
        set_total_tokens ["total_tokens"],
    }
}
