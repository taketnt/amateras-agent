//! Presentation and routing of explicitly requested persistent reasoning.
use crate::agent::reasoning_effort::{is_gpt63_astra_model, route_supports_persistent_reasoning};
use serde_json::Value;

pub const PERSISTENT: &str = "persistent";

#[derive(Clone, Copy)]
pub struct Route<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub base_url: &'a str,
    pub api_mode: &'a str,
    pub account_offers: Option<bool>,
}

fn persistent_offered(
    model: &str,
    provider: &str,
    base_url: &str,
    account_offers: Option<bool>,
) -> bool {
    let provider = if provider.eq_ignore_ascii_case("codex") {
        "openai-codex"
    } else {
        provider
    };
    if !route_supports_persistent_reasoning(provider, model, "", base_url) {
        return false;
    }
    let subscription = provider.trim().eq_ignore_ascii_case("openai-codex")
        || crate::utils::urls::base_url_origin(base_url.trim()).1 == "chatgpt.com";
    !subscription || account_offers != Some(false)
}

pub fn persistent_available(route: Route<'_>) -> bool {
    is_gpt63_astra_model(route.model)
        && matches!(
            route
                .api_mode
                .trim_matches(super::input_sanitize::whitespace)
                .to_ascii_lowercase()
                .as_str(),
            "" | "auto" | "amateras" | "default" | "codex_responses" | "codex_app_server"
        )
        && persistent_offered(
            route.model,
            route.provider,
            route.base_url,
            route.account_offers,
        )
}

pub fn filter_persistent<'a>(levels: &[&'a str], route: Route<'_>) -> Vec<&'a str> {
    if !levels.contains(&PERSISTENT) || persistent_available(route) {
        return levels.to_vec();
    }
    levels
        .iter()
        .copied()
        .filter(|level| *level != PERSISTENT)
        .collect()
}

pub fn is_persistent(effort: &str) -> bool {
    effort
        .trim_matches(super::input_sanitize::whitespace)
        .eq_ignore_ascii_case(PERSISTENT)
}

pub fn ordinary_reasoning_config(
    config: &Value,
    model: &str,
    resolve: impl FnOnce(&Value, &str) -> Option<Value>,
) -> Option<Value> {
    let empty = serde_json::json!({});
    let resolved = resolve(if config.is_object() { config } else { &empty }, model)?;
    (!resolved["effort"].as_str().is_some_and(is_persistent)).then_some(resolved)
}

pub fn persistent_rejection(effort: &str, route: Route<'_>) -> Option<String> {
    if !is_persistent(effort) || persistent_available(route) {
        return None;
    }
    let model = match route.model.trim_matches(super::input_sanitize::whitespace) {
        "" => "unknown",
        name => name,
    };
    Some(format!(
        "Persistent reasoning requires GPT-6.3 Astra on an eligible OpenAI or ChatGPT/Codex route (current model: {model})."
    ))
}

crate::native::inputs::fields! {
    @module option_inputs;
    Resolved {
        effort,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_modes_are_filtered_without_affecting_ordinary_levels() {
        let route = Route {
            provider: "openai",
            model: "gpt-6.3-astra",
            base_url: "",
            api_mode: "chat_completions",
            account_offers: Some(true),
        };
        assert_eq!(
            filter_persistent(&["low", "persistent", "high"], route),
            ["low", "high"]
        );
        assert!(persistent_rejection("\u{1c}PERSISTENT ", route).is_some());
        let config = serde_json::json!({"effort":"persistent"});
        assert!(ordinary_reasoning_config(&config, route.model, |v, _| Some(v.clone())).is_none());
    }
}
