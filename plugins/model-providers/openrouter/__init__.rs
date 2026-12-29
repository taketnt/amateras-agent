//! Static openrouter provider description. Registration is explicit and never reads credentials.
use crate::providers::{__init__::Registry, base::ProviderProfile};
use serde_json::json;

pub fn profile() -> Result<ProviderProfile, String> {
    ProviderProfile::from_mapping(&json!({
        "name": "openrouter",
        "api_mode": "chat_completions",
        "base_url": "https://openrouter.ai/api/v1",
        "auth_type": "api_key",
        "env_vars": [
            "OPENROUTER_API_KEY"
        ],
        "supports_model_listing": true,
        "aliases": [
            "or"
        ],
        "display_name": "OpenRouter",
        "description": "OpenRouter model routing API",
        "signup_url": "https://openrouter.ai/keys",
        "models_url": "https://openrouter.ai/api/v1/models",
        "fallback_models": [
            "anthropic/claude-sonnet-4.6",
            "openai/gpt-5.4",
            "deepseek/deepseek-chat",
            "google/gemini-3.8-flash",
            "google/gemini-3.7-flash",
            "qwen/qwen3-plus"
        ]
    }))
}
pub fn register(registry: &mut Registry) -> Result<(), String> {
    registry.register_provider(profile()?)
}

use serde_json::Value;
const OPTIONAL: [&str; 15] = [
    "claude-3",
    "claude-opus-4-0",
    "claude-opus-4.0",
    "claude-opus-4-1",
    "claude-opus-4.1",
    "claude-sonnet-4-0",
    "claude-sonnet-4.0",
    "claude-opus-4-2025",
    "claude-sonnet-4-2025",
    "claude-opus-4-5",
    "claude-opus-4.5",
    "claude-sonnet-4-5",
    "claude-sonnet-4.5",
    "claude-haiku-4-5",
    "claude-haiku-4.5",
];
const EFFORTS: [&str; 9] = [
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];
pub fn anthropic_reasoning_is_mandatory(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    (m.starts_with("anthropic/") || m.contains("claude"))
        && !OPTIONAL.iter().any(|s| m.contains(*s))
}
pub fn endpoint_pin(model: &str) -> Option<(&'static str, &'static [&'static str])> {
    for base in ["openai/gpt-6-astra", "openai/gpt-6-astra-pro"] {
        match model.strip_prefix(base) {
            Some("") => return Some((base, &["openai", "azure", "azure/us"])),
            Some("-fast") => return Some((base, &["openai/fast"])),
            Some("-flex") => return Some((base, &["openai/flex"])),
            _ => {}
        }
    }
    None
}
fn safe_scope(s: &str) -> bool {
    !s.is_empty() && s.len() <= 512 && s.bytes().all(|b| b.is_ascii_graphic())
}
pub fn sticky_key(session_id: &str) -> Option<&str> {
    if !safe_scope(session_id) {
        return None;
    }
    if session_id.starts_with("cron_") {
        if let Some((rest, time)) = session_id.rsplit_once('_') {
            if let Some((job, date)) = rest.rsplit_once('_') {
                if job.len() > 5
                    && date.len() == 8
                    && time.len() == 6
                    && date.bytes().chain(time.bytes()).all(|b| b.is_ascii_digit())
                {
                    return Some(job);
                }
            }
        }
    }
    Some(session_id)
}
pub fn build_extra_body(model: &str, scope: &str, prefs: &Value, score: &Value) -> Value {
    let mut body = json!({});
    if let Some(key) = sticky_key(scope) {
        body["session_id"] = json!(key)
    }
    let mut provider = json!({});
    for key in ["only", "ignore", "order", "quantizations"] {
        if let Some(values) = prefs[key]
            .as_array()
            .filter(|a| a.iter().all(Value::is_string))
        {
            provider[key] = json!(values)
        }
    }
    for key in [
        "allow_fallbacks",
        "require_parameters",
        "zdr",
        "enforce_distillable_text",
    ] {
        if prefs[key].is_boolean() {
            provider[key] = prefs[key].clone()
        }
    }
    for key in ["sort", "data_collection"] {
        if prefs[key].is_string() {
            provider[key] = prefs[key].clone()
        }
    }
    if let Some((base, tags)) = endpoint_pin(model) {
        if model != base || provider["only"].as_array().is_none_or(|a| a.is_empty()) {
            provider["only"] = json!(tags)
        }
    }
    if provider.as_object().is_some_and(|p| !p.is_empty()) {
        body["provider"] = provider
    }
    if model == "openrouter/pareto-code" {
        if let Some(value) = score
            .as_f64()
            .or_else(|| score.as_str()?.trim().parse().ok())
            .filter(|v| (0.0..=1.0).contains(v))
        {
            body["plugins"] = json!([{"id":"pareto-router","min_coding_score":value}])
        }
    }
    body
}
fn clamp_reasoning_to_catalog(model: &str, config: &Value, caps: &Value) -> Option<Value> {
    let mut cfg = json!({});
    for key in ["enabled", "exclude"] {
        if config[key].is_boolean() {
            cfg[key] = config[key].clone()
        }
    }
    if let Some(tokens) = config["max_tokens"].as_u64() {
        cfg["max_tokens"] = json!(tokens)
    }
    let effort = config["effort"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !effort.is_empty() {
        cfg["effort"] = json!(effort)
    }
    if caps["supports_reasoning"] != true {
        return Some(cfg);
    }
    let supported = caps["supported_efforts"].as_array();
    if cfg["enabled"] == false || effort == "none" {
        let mandatory = caps["mandatory"] == true
            || model.starts_with("openai/")
                && supported.is_some_and(|a| !a.iter().any(|v| v == "none"));
        return (!mandatory).then_some(cfg);
    }
    if let (Some(levels), Some(idx)) = (supported, EFFORTS.iter().position(|s| *s == effort)) {
        let mut choices = EFFORTS
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, name)| levels.iter().any(|v| v.as_str() == Some(**name)));
        if let Some((_, chosen)) = choices
            .clone()
            .filter(|(n, _)| *n <= idx)
            .next_back()
            .or_else(|| choices.next())
        {
            cfg["effort"] = json!(chosen)
        }
    }
    Some(cfg)
}
pub fn build_api_kwargs_extras(
    model: &str,
    reasoning: Option<&Value>,
    supports_reasoning: bool,
    capabilities: &Value,
    scope: &str,
    cache_scope: &str,
) -> (Value, Value) {
    let (mut extra, mut top) = (json!({}), json!({}));
    if let Some((base, _)) = endpoint_pin(model) {
        if base != model {
            top["model"] = json!(base)
        }
    }
    if supports_reasoning {
        if anthropic_reasoning_is_mandatory(model) {
            if let Some(config) = reasoning.filter(|c| c["enabled"] != false) {
                if let Some(effort) = config["effort"]
                    .as_str()
                    .filter(|s| !s.is_empty() && *s != "none")
                {
                    top["verbosity"] = json!(effort)
                }
            }
        } else if let Some(config) = reasoning {
            if let Some(cfg) = clamp_reasoning_to_catalog(model, config, capabilities) {
                extra["reasoning"] = cfg
            }
        } else {
            extra["reasoning"] = json!({"enabled":true,"effort":"medium"});
        }
    }
    if model.starts_with("x-ai/grok-") || model.starts_with("xai/grok-") {
        let key = if cache_scope.contains("::") && safe_scope(cache_scope) {
            Some(cache_scope)
        } else {
            sticky_key(scope)
        };
        if let Some(k) = key {
            top["extra_headers"] = json!({"x-grok-conv-id":k})
        }
    }
    (extra, top)
}
#[derive(Default)]
pub struct ModelListing(Option<Vec<String>>);
impl ModelListing {
    pub fn supplied_models(&mut self, page: &Value) -> Option<&[String]> {
        if self.0.is_none() {
            let rows = page["data"].as_array()?;
            self.0 = Some(
                rows.iter()
                    .filter_map(|r| r["id"].as_str())
                    .map(String::from)
                    .collect(),
            );
        }
        self.0.as_deref()
    }
}
