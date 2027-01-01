//! Structural replay checks only. This module does not own a client or send requests.
use serde_json::{json, Value};
pub const WARMABLE_API_MODES: [&str; 2] = ["anthropic_messages", "chat_completions"];
pub fn carries_marker(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.contains_key("cache_control") || m.values().any(carries_marker),
        Value::Array(a) => a.iter().any(carries_marker),
        _ => false,
    }
}
pub fn has_cache_markers(api: &Value) -> bool {
    ["system", "tools", "messages"]
        .iter()
        .any(|k| carries_marker(&api[*k]))
}
fn effort_on(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        !matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "none" | "off" | "disabled"
        )
    })
}
pub fn requests_effort(api: &Value) -> bool {
    let extra = &api["extra_body"];
    let reasoning = &extra["reasoning"];
    (reasoning.is_object()
        && reasoning["enabled"] != false
        && (!reasoning["effort"].is_string() || effort_on(&reasoning["effort"])))
        || effort_on(&api["reasoning_effort"])
        || effort_on(&extra["reasoning_effort"])
}
pub fn is_replayable(api: &Value, adaptive_thinking: bool) -> bool {
    let thinking = &api["thinking"];
    if thinking["type"] == "enabled" && thinking.get("budget_tokens").is_some() {
        return false;
    }
    adaptive_thinking
        || !api["model"]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("claude")
        || !requests_effort(api)
}
pub fn replay_output_cap(model: &str) -> u64 {
    let reasoning = model.to_ascii_lowercase().split('/').any(|part| {
        part.strip_prefix("gpt-")
            .is_some_and(|s| matches!(s.as_bytes().first(), Some(b'5'..=b'9')))
            || part
                .strip_prefix('o')
                .is_some_and(|s| matches!(s.as_bytes().first(), Some(b'1'..=b'9')))
    });
    if reasoning {
        16
    } else {
        1
    }
}
pub fn bounded_chat_replay(api: &Value, model: &str) -> Option<Value> {
    let mut m = api.as_object()?.clone();
    for k in [
        "stream",
        "stream_options",
        "extra_headers",
        "headers",
        "api_key",
        "authorization",
        "auth",
    ] {
        m.remove(k);
    }
    let key = if m.contains_key("max_completion_tokens") {
        "max_completion_tokens"
    } else {
        "max_tokens"
    };
    for k in ["max_tokens", "max_completion_tokens", "max_output_tokens"] {
        m.remove(k);
        if let Some(body) = m.get_mut("extra_body").and_then(Value::as_object_mut) {
            body.remove(k);
        }
    }
    m.insert(key.into(), json!(replay_output_cap(model)));
    Some(Value::Object(m))
}
pub fn replay_cap_honoured(mode: &str, model: &str, effective: Option<u64>) -> bool {
    let cap = match mode {
        "chat_completions" => replay_output_cap(model),
        "anthropic_messages" => 1,
        _ => return false,
    };
    effective.is_some_and(|n| n > 0 && n <= cap)
}

crate::native::patterns::compiled!(OPENAI_REASONING_MODEL_PATTERN, r#"(^|/)(gpt-[5-9]|o[1-9])"#);

crate::native::inputs::fields! {
    ApiKwargs {
        extra_body || {},
        model || "",
        reasoning_effort,
        thinking,
    }
    Extra {
        reasoning,
        reasoning_effort,
    }
    Kwargs {
        extra_body,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kwargs {
        max_completion_tokens ["max_completion_tokens"],
    }
    Node {
        cache_control ["cache_control"],
    }
    Thinking {
        budget_tokens ["budget_tokens"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Reasoning {
        effort,
        enabled => true,
    }
    Replay {
        max_tokens,
    }
    Thinking {
        type_field ["type"],
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_extra_body ["extra_body"],
    }
}

crate::native::inputs::checks! {
    Thinking {
        type_is_enabled ["type"] eq => "enabled",
    }
}
