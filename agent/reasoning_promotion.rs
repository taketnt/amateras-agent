//! Eligibility only. The caller resolves the model capability and matching route entries.
use serde_json::Value;

pub fn is_signed_thinking_block(block: &Value) -> bool {
    matches!(
        block["type"].as_str(),
        Some("thinking" | "reasoning" | "redacted_thinking")
    ) && ["signature", "data"]
        .iter()
        .any(|k| block[*k].as_str().is_some_and(|v| !v.is_empty()))
}
fn slug(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .trim_start_matches("custom:")
        .replace(['_', ' '], "-")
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
        .map(|s| slug(s))
        .collect();
    let live = |e: &Value| {
        let key = e["provider_key"]
            .as_str()
            .filter(|k| !k.is_empty())
            .or_else(|| e["name"].as_str())
            .unwrap_or_default();
        ids.contains(&slug(key))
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
