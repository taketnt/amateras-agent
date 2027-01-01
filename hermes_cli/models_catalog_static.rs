//! Model identifiers from the pinned static catalog. An entry is a hint, not proof of access.
use super::codex_models::get_codex_model_ids;
use crate::providers::{Registry, ADOPTED_PROVIDERS};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const ANTHROPIC_MODELS: &[&str] = &[
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-fable-5",
    "claude-opus-5-6",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-6",
    "claude-sonnet-5-5",
    "claude-sonnet-5",
    "claude-haiku-5-5",
    "claude-opus-4-8",
    "claude-opus-4-7",
    "claude-opus-4-6",
    "claude-sonnet-4-6",
    "claude-opus-4-5-20251101",
    "claude-sonnet-4-5-20250929",
    "claude-opus-4-20250514",
    "claude-sonnet-4-20250514",
    "claude-haiku-4-5-20251001",
];

pub const VERTEX_MODELS: &[&str] = &[
    "google/gemini-3.8-flash",
    "google/gemini-4-neon",
    "google/gemini-helium",
    "google/gemini-4-hydrogen",
    "google/gemini-4-carbon",
    "google/gemini-4-argon",
    "google/gemini-3.7-flash",
    "google/gemini-3.1-pro-preview",
    "google/gemini-3-pro-preview",
    "google/gemini-3.6-flash",
    "google/gemini-3.5-flash",
    "google/gemini-3.5-flash-lite",
    "google/gemini-3-flash-preview",
    "google/gemini-3.1-flash-lite-preview",
    "google/gemini-3.1-flash-lite",
];

pub const BEDROCK_MODELS: &[&str] = &[
    "us.anthropic.claude-sonnet-5",
    "us.anthropic.claude-opus-5-5",
    "us.anthropic.claude-sonnet-4-6",
    "us.anthropic.claude-opus-4-6-v1",
    "us.anthropic.claude-haiku-4-5-20251001-v1:0",
    "us.anthropic.claude-sonnet-4-5-20250929-v1:0",
    "openai.gpt-6-astra",
    "openai.gpt-6.1-sol",
    "openai.gpt-6.1-terra",
    "openai.gpt-6-sol",
    "openai.gpt-6-luna",
    "openai.gpt-5.5",
    "openai.gpt-5.6-sol",
    "openai.gpt-5.6-terra",
    "openai.gpt-5.6-luna",
    "openai.gpt-5.4",
    "us.amazon.nova-pro-v1:0",
    "us.amazon.nova-lite-v1:0",
    "us.amazon.nova-micro-v1:0",
    "deepseek.v3.2",
    "us.meta.llama4-maverick-17b-instruct-v1:0",
    "us.meta.llama4-scout-17b-instruct-v1:0",
];

pub const OPENROUTER_MODELS: &[&str] = &[
    "anthropic/claude-fable-5.2",
    "anthropic/claude-opus-5.6",
    "anthropic/claude-sonnet-5.6",
    "anthropic/claude-haiku-5.5",
    "openai/gpt-6.3-astra",
    "openai/gpt-6.2-astra",
    "openai/gpt-6.2-astra-pro",
    "openai/gpt-6.2-sol",
    "openai/gpt-6.2-sol-pro",
    "openai/gpt-6.1-terra",
    "openai/gpt-6-luna",
    "openai/gpt-6-luna-pro",
    "openai/gpt-5.5",
    "openai/gpt-5.5-pro",
    "openai/gpt-5.4-mini",
    "google/gemini-4-neon",
    "google/gemini-helium",
    "google/gemini-4-hydrogen",
    "google/gemini-4-carbon",
    "google/gemini-4-argon",
    "google/gemini-3.8-flash",
    "x-ai/grok-4.7",
    "deepseek/deepseek-v4-pro",
    "deepseek/deepseek-v4-pro-0813",
    "deepseek/deepseek-v4.1-flash",
    "deepseek/deepseek-v4.1-flash-1214",
    "deepseek/deepseek-v4.1-flash-1017",
    "qwen/qwen3.8-max-0902",
    "qwen/qwen3.8-flash",
    "moonshotai/kimi-k3",
    "minimax/minimax-m3",
    "z-ai/glm-5.3",
    "z-ai/glm-5.3-flash",
    "z-ai/glm-5.3-flashx",
    "xiaomi/mimo-v2.6-pro",
    "xiaomi/mimo-v2.6-flash",
    "xiaomi/mimo-v2.6-pro-ultraspeed",
    "tencent/hy4-preview",
    "stepfun/step-3.7-flash",
    "nvidia/nemotron-3-super-120b-a12b",
    "meta/muse-spark-1.3",
    "meta/muse-spark-1.3-contributor",
    "sakana/fugu-ultra",
    "upstage/solar-pro4",
    "amazon/ergo-1.0",
    "openrouter/pareto-code",
    "nvidia/nemotron-3-ultra-550b-a55b:free",
    "nvidia/nemotron-3.5-lightning:free",
];

pub fn canonical_provider(input: &str) -> Option<&'static str> {
    super::providers::canonical_provider(input)
}

pub fn models_for(provider: &str) -> Vec<String> {
    let ids = match canonical_provider(provider) {
        Some("anthropic") => ANTHROPIC_MODELS,
        Some("bedrock") => BEDROCK_MODELS,
        Some("vertex") => VERTEX_MODELS,
        Some("openrouter") => OPENROUTER_MODELS,
        Some("openai-codex") => return get_codex_model_ids(None, &Value::Null, None),
        // Foundry deployment identifiers and custom endpoint models are profile-specific.
        _ => return Vec::new(),
    };
    ids.iter().map(|id| id.to_string()).collect()
}

pub fn models_for_registry(provider: &str, registry: &Registry) -> Vec<String> {
    let Some(slug) = canonical_provider(provider) else {
        return Vec::new();
    };
    let ids = models_for(slug);
    if !ids.is_empty() {
        return ids;
    }
    let Some(profile) = registry.get_provider_profile(slug) else {
        return ids;
    };
    let mut seen = BTreeSet::new();
    profile
        .strings("static_models")
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control) && seen.insert(*s))
        .map(str::to_owned)
        .collect()
}

pub fn listed_canonical_providers(
    registry: &Registry,
    configured: impl Fn(&str) -> bool,
) -> Vec<&'static str> {
    let hidden = registry.unlisted_provider_names(configured);
    [
        "openrouter",
        "anthropic",
        "openai-codex",
        "vertex",
        "bedrock",
        "azure-foundry",
        "custom",
    ]
    .into_iter()
    .filter(|p| ADOPTED_PROVIDERS.contains(p) && !hidden.contains(*p))
    .collect()
}

pub fn provider_group_for_slug(provider: &str) -> &'static str {
    if canonical_provider(provider) == Some("openai-codex") {
        "openai"
    } else {
        ""
    }
}

/// No adopted family currently includes two distinct authentication routes.
pub fn group_providers(slugs: &[&str]) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    slugs
        .iter()
        .filter_map(|s| canonical_provider(s))
        .filter(|s| seen.insert(*s))
        .map(|slug| json!({"kind":"single","slug":slug}))
        .collect()
}

crate::native::records::snapshot! {
    pub struct ProviderEntry {
        slug: String,
        label: String,
        tui_desc: String,
    }
}

pub const ORDERED_XAI_ROWS: &[&str] = &["xai", "xai-oauth"];

pub fn lookup_openrouter_descriptions(key: &str) -> Option<&'static str> {
    match key {
        "deepseek/deepseek-v4-pro-0813" => Some("dated snapshot of v4-pro"),
        "deepseek/deepseek-v4.1-flash-1017" | "deepseek/deepseek-v4.1-flash-1214" => {
            Some("dated snapshot of v4.1-flash")
        }
        "moonshotai/kimi-k3" => Some("recommended"),
        "z-ai/glm-5.3" => Some("default"),
        "z-ai/glm-5.3-flashx" => Some("high-speed tier of glm-5.3-flash"),
        "openrouter/pareto-code" => {
            Some("auto-routes to cheapest coder meeting openrouter.min_coding_score")
        }
        _ => None,
    }
}

pub const ORDERED_XAI_CURATED_EXTRAS: &[&str] = &["grok-4.6", "grok-4.5", "grok-composer-2.5-fast"];

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        xai,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Xai {
        models,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_empty_deployments() {
        assert_eq!(models_for("claude"), models_for("anthropic"));
        assert_eq!(models_for("chatgpt").len(), 10);
        assert!(models_for("azure-foundry").is_empty());
        assert!(models_for("custom").is_empty());
        assert!(models_for("unconfigured").is_empty());
        assert_eq!(group_providers(&["claude", "anthropic", "aws"]).len(), 2);
    }

    #[test]
    fn no_duplicate_or_empty_ids() {
        for provider in ADOPTED_PROVIDERS {
            let ids = models_for(provider);
            assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
            assert!(ids.iter().all(|id| !id.is_empty()));
        }
    }
}
