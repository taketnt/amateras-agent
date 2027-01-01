//! Eligibility only. The caller resolves the model capability and matching route entries.
use crate::hermes_cli::providers::custom_provider_slug;
use serde_json::Value;

pub fn is_signed_thinking_block(block: &Value) -> bool {
    matches!(
        block["type"].as_str(),
        Some("thinking" | "reasoning" | "redacted_thinking")
    ) && ["signature", "data"]
        .iter()
        .any(|k| crate::native::json_truthy(&block[*k]))
}
pub fn answer_in_reasoning_capability(
    agent: &Value,
    configured: Option<bool>,
    entries: &[Value],
    is_local: bool,
) -> bool {
    let get = |k: &str| {
        agent[k]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
    };
    let provider = get("provider");
    let url = get("base_url");
    let host = url
        .split_once("://")
        .map_or(url.as_str(), |(_, s)| s)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .trim_end_matches('.');
    if provider == "openrouter" || host == "openrouter.ai" || host.ends_with(".openrouter.ai") {
        return false;
    }
    if !matches!(get("api_mode").as_str(), "" | "chat_completions") {
        return false;
    }
    if let Some(answer) = configured {
        return answer;
    }
    let ids: Vec<_> = [provider, get("requested_provider")]
        .iter()
        .filter(|s| s.starts_with("custom:"))
        .map(|s| custom_provider_slug(s, ""))
        .collect();
    let live = |e: &Value| {
        ids.contains(&custom_provider_slug(
            e["name"].as_str().unwrap_or_default(),
            e["provider_key"].as_str().unwrap_or_default(),
        ))
    };
    let specific = entries.iter().any(live);
    let mut enabled = false;
    for entry in entries.iter().filter(|e| !specific || live(e)) {
        match entry["capabilities"]["answer_in_reasoning"].as_bool() {
            Some(false) => return false,
            Some(true) => enabled = true,
            None => {}
        }
    }
    enabled || (is_local && get("model").contains("nemotron-3.5-lightning"))
}

#[test]
fn route_identity_preserves_underscores_and_blocks_signed_content() {
    use serde_json::json;
    let entries = [
        json!({"name":"first","provider_key":"a_b","capabilities":{"answer_in_reasoning":true}}),
        json!({"name":"a b","capabilities":{"answer_in_reasoning":false}}),
    ];
    assert!(answer_in_reasoning_capability(
        &json!({"provider":"custom:a_b"}),
        None,
        &entries,
        false
    ));
    assert!(!answer_in_reasoning_capability(
        &json!({"provider":"custom:a-b"}),
        None,
        &entries,
        false
    ));
    assert!(!answer_in_reasoning_capability(
        &json!({"base_url":"https://openrouter.ai/api"}),
        Some(true),
        &[],
        true
    ));
    assert!(is_signed_thinking_block(
        &json!({"type":"redacted_thinking","data":[1]})
    ));
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        data,
        type_field ["type"],
    }
}
