//! Reasoning controls are pure request projections. No provider is called here.
use crate::utils::urls::base_url_origin;
use serde_json::{json, Value};

pub const EFFORT_LADDER: &[&str] = &[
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
pub const OPENAI_COMPAT_WIRE_EFFORTS: &[&str] =
    &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
pub const CODEX_GPT56_EFFORTS: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];
pub const CODEX_LEGACY_EFFORTS: &[&str] = &["none", "low", "medium", "high", "xhigh"];
pub const CODEX_ASTRA_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
pub const GEMINI4_THINKING_LEVELS: &[&str] = &["low", "medium", "high"];

fn bare(model: &str) -> String {
    model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn variant(model: &str) -> String {
    let id = bare(model);
    id.strip_suffix("-900k").unwrap_or(&id).to_owned()
}

pub fn high_effort_enabled(config: &serde_json::Value) -> bool {
    if config["enabled"] == false {
        return false;
    }
    let Some(effort) = config["effort"].as_str() else {
        return false;
    };
    EFFORT_LADDER
        .iter()
        .skip_while(|level| **level != "high")
        .any(|level| level.eq_ignore_ascii_case(effort.trim()))
}

pub fn is_astra_model(model: &str) -> bool {
    variant(model) == "gpt-6-astra"
}

pub fn is_gpt62_model(model: &str) -> bool {
    matches!(variant(model).as_str(), "gpt-6.2-astra" | "gpt-6.2-sol")
}

pub fn is_gpt63_astra_model(model: &str) -> bool {
    variant(model) == "gpt-6.3-astra"
}

pub fn model_supports_persistent_reasoning(model: &str) -> bool {
    is_gpt63_astra_model(model)
}

pub fn route_supports_persistent_reasoning(
    provider: &str,
    model: &str,
    api_mode: &str,
    base_url: &str,
) -> bool {
    if !model_supports_persistent_reasoning(model)
        || !matches!(
            api_mode.trim().to_ascii_lowercase().as_str(),
            "" | "codex_responses" | "codex_app_server" | "auto" | "amateras" | "default"
        )
    {
        return false;
    }
    let url = base_url.trim();
    let (scheme, host, port) = base_url_origin(url);
    let path = url
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('/'))
        .map(|(_, path)| {
            path.split(['?', '#'])
                .next()
                .unwrap_or_default()
                .trim_end_matches('/')
        })
        .unwrap_or_default();
    let secure = scheme == "https" && port == 443 && !url.contains('@');
    let codex = secure
        && host == "chatgpt.com"
        && (path == "backend-api/codex" || path.starts_with("backend-api/codex/"));
    let direct = secure
        && matches!(
            host.as_str(),
            "api.openai.com" | "us.api.openai.com" | "eu.api.openai.com"
        );
    match provider.trim().to_ascii_lowercase().as_str() {
        "openai-codex" => url.is_empty() || codex,
        "openai" | "openai-api" => url.is_empty() || direct,
        "" | "custom" => codex || direct,
        _ => false,
    }
}

pub fn codex_supported_efforts(model: &str) -> &'static [&'static str] {
    let id = bare(model);
    if is_astra_model(model)
        || is_gpt62_model(model)
        || is_gpt63_astra_model(model)
        || id.starts_with("gpt-6.1-sol")
    {
        CODEX_ASTRA_EFFORTS
    } else if id.contains("gpt-5.6")
        || id.starts_with("gpt-6-sol")
        || id.starts_with("gpt-6-luna")
        || variant(model) == "gpt-daybreak-blue-latest"
    {
        CODEX_GPT56_EFFORTS
    } else {
        CODEX_LEGACY_EFFORTS
    }
}

fn rank(s: &str) -> Option<usize> {
    EFFORT_LADDER
        .iter()
        .position(|v| v.eq_ignore_ascii_case(s.trim()))
}

pub fn clamp_effort(effort: &str, supported: &[&str], overrides: Option<&Value>) -> String {
    let Some(wanted) = rank(effort) else {
        return effort.to_owned();
    };
    let levels: Vec<_> = supported.iter().filter_map(|s| rank(s)).collect();
    if levels.contains(&wanted) || levels.is_empty() {
        return effort.to_owned();
    }
    if let Some(mapped) = overrides.and_then(|v| v[EFFORT_LADDER[wanted]].as_str()) {
        if rank(mapped).is_some_and(|r| levels.contains(&r)) {
            return mapped.to_owned();
        }
    }
    let candidates = levels.iter().copied().filter(|n| *n > 0);
    let lower = candidates.clone().filter(|n| *n < wanted).max();
    lower
        .or_else(|| candidates.min())
        .map_or(effort, |n| EFFORT_LADDER[n])
        .to_owned()
}

pub fn requested_effort(config: &Value) -> Option<String> {
    if config["enabled"] == false {
        return None;
    }
    config["effort"]
        .as_str()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

pub fn clamp_reasoning_config(cfg: &Value, supported: &[&str], overrides: Option<&Value>) -> Value {
    let mut result = cfg.clone();
    let raw = cfg["effort"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let clamped = clamp_effort(&raw, supported, overrides);
    if raw != clamped {
        result["effort"] = json!(clamped);
    }
    result
}

pub fn clamp_config_to_levels(cfg: &Value, levels: &[&str]) -> Value {
    if requested_effort(cfg).is_none_or(|s| s == "none") {
        cfg.clone()
    } else {
        clamp_reasoning_config(cfg, levels, None)
    }
}

pub fn generic_nested_reasoning(cfg: &Value) -> Value {
    if cfg.as_object().is_none_or(|m| m.is_empty()) {
        return json!({});
    }
    if cfg["enabled"] == false {
        return json!({"reasoning":{"enabled":false}});
    }
    let effort = cfg["effort"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("medium");
    json!({"reasoning":{"enabled":true,"effort":effort}})
}

pub fn thinking_toggle_extras(
    cfg: &Value,
    levels: &[&str],
    overrides: Option<&Value>,
    always_emit_toggle: bool,
) -> (Value, Value) {
    if cfg["enabled"] == false {
        return (json!({"thinking":{"type":"disabled"}}), json!({}));
    }
    let enabled = json!({"thinking":{"type":"enabled"}});
    let level = requested_effort(cfg)
        .filter(|s| s != "none")
        .map(|s| clamp_effort(&s, levels, overrides));
    if let Some(value) = level.filter(|v| levels.contains(&v.as_str())) {
        let toggle = if always_emit_toggle {
            enabled
        } else {
            json!({})
        };
        return (toggle, json!({"reasoning_effort":value}));
    }
    (enabled, json!({}))
}

pub fn bare_gemini_model_id(model: &str) -> &str {
    let name = model.trim();
    if let Some((prefix, rest)) = name.split_once('/') {
        if (prefix.eq_ignore_ascii_case("google") || prefix.eq_ignore_ascii_case("gemini"))
            && !rest.trim().is_empty()
        {
            return rest.trim();
        }
    }
    name
}
pub fn gemini_top_thinking_level(model: &str, reasoning: &Value, mut config: Value) -> Value {
    let name = bare_gemini_model_id(model).to_ascii_lowercase();
    let effort = reasoning["effort"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if [
        "gemini-4-hydrogen",
        "gemini-4-neon",
        "gemini-helium",
        "gemini-4-helium",
    ]
    .iter()
    .any(|&m| name.starts_with(m))
        && matches!(effort.as_str(), "xhigh" | "max" | "ultra" | "persistent")
        && config["thinkingLevel"] == "high"
    {
        config["thinkingLevel"] = json!("xhigh");
    }
    config
}
pub fn gemini_thinking_config(model: &str, reasoning: &Value) -> Option<Value> {
    let raw = super::gemini_model_family::build_gemini_thinking_config(model, reasoning)?;
    Some(gemini_top_thinking_level(model, reasoning, raw))
}

fn normalize_declared(raw: &Value) -> Vec<&'static str> {
    let mut out = Vec::new();
    for item in raw
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if let Some(&level) = OPENAI_COMPAT_WIRE_EFFORTS
            .iter()
            .find(|s| s.eq_ignore_ascii_case(item.trim()))
        {
            if !out.contains(&level) {
                out.push(level);
            }
        }
    }
    out
}

/// Entries must have been resolved against the current profile and endpoint.
pub fn declared_reasoning_efforts(model: &str, entries: &[Value]) -> Vec<&'static str> {
    let wanted = model.trim();
    if wanted.is_empty() {
        return vec![];
    }
    for entry in entries {
        let Some(models) = entry["models"].as_object() else {
            continue;
        };
        let item = models.get(wanted).filter(|m| m.is_object()).or_else(|| {
            models
                .iter()
                .find(|(name, m)| name.trim().eq_ignore_ascii_case(wanted) && m.is_object())
                .map(|(_, v)| v)
        });
        if let Some(item) = item {
            let levels = normalize_declared(&item["reasoning_efforts"]);
            if !levels.is_empty() {
                return levels;
            }
        }
    }
    vec![]
}

pub fn declared_route_efforts(model: &str, entries: &[Value]) -> Vec<&'static str> {
    let mut levels = declared_reasoning_efforts(model, entries);
    if !levels.is_empty() && !levels.contains(&"none") {
        levels.insert(0, "none");
    }
    levels
}

/// All defaults and declarations are local values from the bound session.
#[derive(Default)]
pub struct Route<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub api_mode: &'a str,
    pub base_url: &'a str,
    pub entries: &'a [Value],
    pub local_efforts: &'a [&'a str],
    pub overrides: Option<&'a Value>,
    pub ordinary: Option<&'a Value>,
    pub profile_default: Option<&'a Value>,
}

impl Route<'_> {
    fn persistent(&self) -> bool {
        route_supports_persistent_reasoning(self.provider, self.model, self.api_mode, self.base_url)
    }

    pub fn explicit_route_efforts(&self) -> Vec<&str> {
        let mut levels = declared_route_efforts(self.model, self.entries);
        if levels.is_empty() && !self.local_efforts.is_empty() {
            levels.push("none");
            for level in self.local_efforts {
                if let Some(n) = rank(level).filter(|n| *n > 0 && *n < 7) {
                    levels.push(EFFORT_LADDER[n]);
                }
            }
        }
        levels
    }

    pub fn offered_effort_levels(&self) -> Vec<&str> {
        let explicit = self.explicit_route_efforts();
        EFFORT_LADDER
            .iter()
            .copied()
            .filter(|s| *s == "none" || explicit.is_empty() || explicit.contains(s))
            .filter(|s| *s != "persistent" || self.persistent())
            .collect()
    }

    pub fn route_supported_efforts(&self) -> Vec<&str> {
        if self.provider.trim().eq_ignore_ascii_case("openai-codex") {
            let mut levels = codex_supported_efforts(self.model).to_vec();
            if self.api_mode == "codex_app_server" && levels.contains(&"max") {
                levels.push("ultra");
            }
            if self.persistent() {
                levels.push("persistent");
            }
            return levels;
        }
        let levels = self.explicit_route_efforts();
        if !levels.is_empty() {
            return levels;
        }
        if self.persistent() {
            let mut levels = codex_supported_efforts(self.model).to_vec();
            levels.push("persistent");
            return levels;
        }
        OPENAI_COMPAT_WIRE_EFFORTS.to_vec()
    }

    pub fn route_effort(&self, effort: &str) -> String {
        clamp_effort(effort, &self.route_supported_efforts(), self.overrides)
    }

    pub fn clamp_chat_reasoning(&self, cfg: &Value) -> Value {
        let levels = self.explicit_route_efforts();
        let levels = if levels.is_empty() {
            OPENAI_COMPAT_WIRE_EFFORTS
        } else {
            &levels
        };
        clamp_reasoning_config(cfg, levels, self.overrides)
    }

    fn ordinary_effort_sent(&self) -> String {
        if self.ordinary.is_some_and(|cfg| cfg["enabled"] == false) {
            return "none".into();
        }
        let default = self
            .ordinary
            .and_then(requested_effort)
            .or_else(|| self.profile_default.and_then(requested_effort));
        let mode = self.api_mode.trim().to_ascii_lowercase();
        let codex = mode == "codex_responses"
            || (matches!(mode.as_str(), "" | "auto" | "amateras" | "default")
                && self.provider.trim().eq_ignore_ascii_case("openai-codex"));
        self.route_effort(
            default
                .as_deref()
                .unwrap_or(if codex { "medium" } else { "" }),
        )
    }

    pub fn session_effort_wire(&self, effort: &str) -> String {
        match effort {
            "none" => String::new(),
            "persistent" if self.route_effort(effort) != effort => self.ordinary_effort_sent(),
            "" => {
                let default = self
                    .profile_default
                    .and_then(requested_effort)
                    .unwrap_or_default();
                let sent = self.route_effort(&default);
                if sent == default {
                    String::new()
                } else {
                    sent
                }
            }
            _ => self.route_effort(effort),
        }
    }

    pub fn effort_display_label(&self, effort: &str) -> String {
        let requested = effort.trim().to_ascii_lowercase();
        let clamped = self.route_effort(&requested);
        if clamped == requested || requested.is_empty() {
            requested
        } else if requested == "persistent" {
            persistent_status_label(&self.ordinary_effort_sent())
        } else {
            format!("{requested} (sends {clamped} on this route)")
        }
    }
}

pub fn persistent_status_label(wire: &str) -> String {
    if wire == "persistent" {
        return "persistent".into();
    }
    let level = if wire.is_empty() {
        "the default effort"
    } else {
        wire
    };
    format!("persistent (sends {level} on this route)")
}

fn word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn supported_list(text: &str) -> Option<&str> {
    for (index, label) in text.match_indices("supported level") {
        if text[..index].chars().next_back().is_some_and(word) {
            continue;
        }
        let tail = &text[index + label.len()..];
        let tail = tail.strip_prefix('s').unwrap_or(tail).trim_start();
        let Some(body) = tail.strip_prefix(':').map(str::trim_start) else {
            continue;
        };
        let end = body
            .find(|c| !word(c) && !matches!(c, ' ' | ',' | '-'))
            .unwrap_or(body.len());
        if end > 0 {
            return Some(&body[..end]);
        }
    }
    for (idx, _) in text.match_indices("supported") {
        if !text[..idx].ends_with(['\'', '"']) {
            continue;
        }
        let after = &text[idx + "supported".len()..];
        let after = after.strip_prefix('\\').unwrap_or(after);
        let Some(after) = after.strip_prefix('\'').or_else(|| after.strip_prefix('"')) else {
            continue;
        };
        if let Some((body, _)) = after
            .trim_start()
            .strip_prefix(':')
            .and_then(|s| s.trim_start().strip_prefix('['))
            .and_then(|s| s.split_once(']'))
        {
            return Some(body);
        }
    }
    None
}

pub fn rejection_listed_efforts(message: &str) -> Vec<&'static str> {
    let text = message.to_ascii_lowercase();
    let mut levels = Vec::new();
    for value in supported_list(&text)
        .unwrap_or_default()
        .split(|c| c != '-' && !word(c))
    {
        if let Some(n) = rank(value) {
            let level = EFFORT_LADDER[n];
            if !levels.contains(&level) {
                levels.push(level);
            }
        }
    }
    levels
}

crate::hermes_cli::config::readers! {
    ReasoningConfig {
        effort,
        enabled,
    }
    ThinkingConfig {
        thinking_level ["thinkingLevel"],
    }
    ModelCfg {
        reasoning_efforts,
    }
}

pub fn matches_astra_model_ids(value: &str) -> bool {
    matches!(value, "gpt-6-astra" | "gpt-6-astra-900k")
}

pub const ORDERED_DASHSCOPE_PRESERVE_MODELS: &[&str] =
    &["qwen3.6", "qwen3.7", "qwen3.8", "kimi-k2.6", "kimi-k2.7"];

crate::native::patterns::compiled!(KIMI_K3_SLUG_PATTERN, r#"(?:^|[^a-z0-9])k3(?:[^a-z0-9]|$)"#);

crate::native::patterns::compiled!(
    REJECTION_LEVEL_LIST_PATTERN,
    r#"\bsupported levels?\s*:\s*([\w ,-]+)"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        models,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Bare {
        gpt_5_6 ["gpt-5.6"],
    }
    Declared {
        none ["none"],
    }
    Supported {
        max ["max"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ModelCfg {
        reasoning_efforts,
    }
    Ordinary {
        enabled,
    }
    ReasoningConfig {
        enabled,
    }
    ThinkingConfig {
        thinking_level ["thinkingLevel"],
    }
}

crate::native::inputs::checks! {
    Ordinary {
        enabled_is_false ["enabled"] eq => false,
    }
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
    }
    ThinkingConfig {
        thinking_level_is_high ["thinkingLevel"] eq => "high",
    }
}

crate::native::inputs::normalized! {
    ReasoningConfig {
        effort_strip_lower ["effort"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_model_and_route() {
        let model = "vendor/OpenAI/GPT-6.3-Astra-900K";
        assert!(is_gpt63_astra_model(model));
        assert!(!is_gpt63_astra_model("gpt-6.3-astra-preview"));
        let mut route = Route {
            provider: "openai-codex",
            model,
            api_mode: "codex_app_server",
            ..Default::default()
        };
        assert!(route.route_supported_efforts().contains(&"ultra"));
        assert_eq!(route.session_effort_wire("persistent"), "persistent");
        route.api_mode = "codex_responses";
        route.base_url = "https://chatgpt.com.example.org/backend-api/codex";
        assert!(!route.persistent());
        assert_eq!(route.session_effort_wire("persistent"), "medium");
        route.base_url = "https://chatgpt.com/backend-api/codex";
        assert!(route.persistent());
    }

    #[test]
    fn clamp_and_declared_levels() {
        let entries =
            [json!({"models":{"Model":{"reasoning_efforts":["HIGH","low","high","ultra"]}}})];
        let levels = declared_route_efforts("model", &entries);
        assert_eq!(levels, ["none", "high", "low"]);
        assert_eq!(clamp_effort("medium", &levels, None), "low");
        assert_eq!(clamp_effort("minimal", &levels, None), "low");
        assert_eq!(
            clamp_effort("medium", &levels, Some(&json!({"medium":"high"}))),
            "high"
        );
        let cfg = json!({"enabled":false,"effort":"high"});
        assert_eq!(clamp_config_to_levels(&cfg, &["low"]), cfg);
    }

    #[test]
    fn rejected_values_are_not_offered() {
        assert!(rejection_listed_efforts("unsupported levels: max").is_empty());
        assert!(rejection_listed_efforts("not supported: ['max']").is_empty());
        assert_eq!(
            rejection_listed_efforts("Supported levels: low-latency, HIGH, high"),
            ["high"]
        );
        assert_eq!(
            rejection_listed_efforts(r#"{\"supported\":[\"low\",\"max\"]}"#),
            ["low", "max"]
        );
    }
}
