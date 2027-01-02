//! Eligibility projections only. Never modify the runtime endpoint or provider.
use crate::utils::urls::{base_url_host_matches, base_url_hostname};

const EU_FAST: &[&str] = &[
    "gpt-6.2-astra",
    "gpt-6.2-sol",
    "gpt-6.1-sol",
    "gpt-6.1-terra",
    "gpt-6-luna",
];

/// `provider: openai` runs as `custom` at OpenAI's own host, so only the tier gate sees it as
/// the direct API. The static aliases `normalize_provider` maps to `custom` are `local`,
/// `ollama` and `vllm`; plugin catalog aliases never target a built-in slug.
pub fn openai_tier_route<'a>(
    model_id: Option<&str>,
    provider: Option<&'a str>,
    base_url: Option<&'a str>,
    tier: Option<&str>,
) -> (Option<&'a str>, Option<&'a str>) {
    let normalized = provider
        .unwrap_or_default()
        .trim_matches(super::input_sanitize::whitespace)
        .to_lowercase();
    let direct = matches!(normalized.as_str(), "custom" | "local" | "ollama" | "vllm")
        && base_url_host_matches(base_url.unwrap_or_default(), "api.openai.com");
    let regional = openai_fast_region_allows(base_url, model_id, tier);
    (
        if direct { Some("openai-api") } else { provider },
        if regional {
            Some("https://api.openai.com")
        } else {
            base_url
        },
    )
}

pub fn openai_fast_region_allows(
    base_url: Option<&str>,
    model_id: Option<&str>,
    tier: Option<&str>,
) -> bool {
    match base_url_hostname(base_url.unwrap_or_default()).as_str() {
        "us.api.openai.com" => true,
        "eu.api.openai.com" => {
            let model = model_id
                .unwrap_or_default()
                .trim_matches(super::input_sanitize::whitespace)
                .to_lowercase();
            let base = model
                .strip_suffix("-900k")
                .unwrap_or(&model)
                .trim_end_matches(super::input_sanitize::whitespace);
            let bare = base.split_once('/').map_or(base, |(_, id)| id);
            let id = bare.split(':').next().unwrap_or_default();
            EU_FAST.contains(&id)
                && !(tier == Some("ultrafast") && matches!(id, "gpt-6.2-astra" | "gpt-6.2-sol"))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_case_folds_like_python_lower() {
        let eu = Some("https://eu.api.openai.com");
        // U+212A KELVIN SIGN lowercases to "k", so the -900K alias is stripped as upstream does.
        assert!(openai_fast_region_allows(
            eu,
            Some("GPT-6-LUNA-900\u{212A}"),
            None
        ));
        let direct = Some("https://api.openai.com/v1");
        assert_eq!(
            openai_tier_route(None, Some("VLLM"), direct, None),
            (Some("openai-api"), direct)
        );
        // Unmapped aliases (the managed llama.cpp runtime) and plain `openai` keep their identity.
        for provider in ["llamacpp", "llama.cpp", "openai"] {
            assert_eq!(
                openai_tier_route(None, Some(provider), direct, None).0,
                Some(provider)
            );
        }
    }

    #[test]
    fn regional_model_variants_and_host_boundaries() {
        let eu = Some("https://eu.api.openai.com");
        for (i, id) in [
            "gpt-6.2-astra",
            "gpt-6.2-sol",
            "gpt-6.1-sol",
            "gpt-6.1-terra",
            "gpt-6-luna",
        ]
        .iter()
        .enumerate()
        {
            let variant = format!("\u{1f}vendor/{id} -900K");
            assert!(openai_fast_region_allows(eu, Some(&variant), None));
            assert_eq!(
                openai_fast_region_allows(
                    eu,
                    Some(&format!("vendor/{id}:preview")),
                    Some("ultrafast")
                ),
                i >= 2
            );
        }
        assert_eq!(
            openai_tier_route(None, Some("LOCAL\u{1c}"), eu, None),
            (Some("openai-api"), eu)
        );
        assert!(openai_fast_region_allows(
            Some("https://us.api.openai.com"),
            None,
            None
        ));
        for url in [
            "https://jp.api.openai.com",
            "https://example.org/us.api.openai.com",
        ] {
            assert!(!openai_fast_region_allows(
                Some(url),
                Some("gpt-6-luna"),
                None
            ));
        }
    }

    #[test]
    fn eligibility_preserves_proxy_and_excludes_eu_ultrafast() {
        let eu = Some("https://eu.api.openai.com/v1");
        let model = Some("OpenAI/GPT-6.2-Astra-900K");
        assert!(openai_fast_region_allows(eu, model, Some("fast")));
        assert!(!openai_fast_region_allows(eu, model, Some("ultrafast")));
        assert!(!openai_fast_region_allows(eu, Some("gpt-6-astra"), None));
        let custom = Some("custom");
        let proxy = Some("https://eu.api.openai.com.example.org");
        assert_eq!(
            openai_tier_route(model, custom, proxy, None),
            (custom, proxy)
        );
        assert_eq!(
            openai_tier_route(model, custom, eu, None),
            (Some("openai-api"), Some("https://api.openai.com"))
        );
        assert!(openai_fast_region_allows(
            Some("https://us.api.openai.com"),
            None,
            None
        ));
    }
}
