//! Provider-reported credit limits for a single completion. No client or key management.

/// An account with a partial output allowance can finish a smaller answer.
/// Reject fractions and malformed separators instead of guessing a token cap.
pub fn affordable_max_tokens_from_error(message: &str) -> Option<u64> {
    let lower = message.to_ascii_lowercase();
    let tail = lower.split_once("can only afford")?.1;
    if !tail.starts_with(char::is_whitespace) {
        return None;
    }
    let tail = tail.trim_start();
    let n = tail
        .find(|c: char| !c.is_ascii_digit() && c != ',')
        .unwrap_or(tail.len());
    let digits = tail[..n].trim_end_matches(',');
    let suffix = &tail[n..];
    if suffix.starts_with(char::is_alphabetic)
        || suffix
            .strip_prefix('.')
            .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
    {
        return None;
    }
    let mut groups = digits.split(',');
    let first = groups.next()?;
    if first.is_empty()
        || (digits.contains(',') && first.len() > 3)
        || groups.any(|part| part.len() != 3)
    {
        return None;
    }
    let cap = digits
        .replace(',', "")
        .parse::<u64>()
        .ok()?
        .checked_sub(64)?;
    (cap >= 512).then_some(cap)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_OPENROUTER_CACHE", InputType::Text, None),
        Input::new("AMATERAS_OPENROUTER_CACHE_TTL", InputType::Text, None),
        Input::new("OPENAI_BASE_URL", InputType::Text, None),
    ]
};

/// Only the Codex route applies a raised trigger for capped context windows.
pub fn compression_threshold_for_model(
    model: &str,
    provider: &str,
    autoraise: bool,
) -> Option<f64> {
    let slug = model.trim().rsplit('/').next()?.to_ascii_lowercase();
    if slug == "trinity-large-thinking" {
        return Some(0.75);
    }
    if !provider.trim().eq_ignore_ascii_case("openai-codex") || slug.ends_with("-900k") {
        return None;
    }
    if slug == "gpt-5.3-codex-spark" {
        return Some(0.70);
    }
    let capped = if slug.contains("astra") {
        !slug.contains("900k")
    } else {
        slug == "gpt-daybreak-blue-latest"
            || [
                "gpt-5.4",
                "gpt-5.5",
                "gpt-5.6",
                "gpt-6-sol",
                "gpt-6.1-sol",
                "gpt-6-luna",
            ]
            .iter()
            .any(|family| {
                slug.strip_prefix(family)
                    .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(['-', '.']))
            })
    };
    (autoraise && capped).then_some(0.85)
}

crate::hermes_cli::config::readers! {
    LocalCfg {
        model_default_headers ["model", "default_headers"],
        model_extra_headers ["model", "extra_headers"],
    }
    OrConfig {
        response_cache => false,
        response_cache_ttl => 300,
    }
    ReasoningCfg {
        enabled,
        effort,
    }
    Cfg {
        auxiliary_free_only ["auxiliary", "free_only"] => false,
        auxiliary_openrouter_model ["auxiliary", "openrouter_model"],
    }
    ModelCfg {
        default,
        provider,
        base_url,
    }
    LoadConfig {
        auxiliary_transient_retries ["auxiliary", "transient_retries"],
    }
    TaskConfig {
        provider => "",
        model => "",
        base_url => "",
        api_key => "",
        key_env,
        api_key_env,
        api_mode,
        extra_body,
        reasoning_effort,
    }
    Config {
        provider,
        model,
        reasoning_effort,
    }
    ReasoningConfig {
        enabled,
    }
}

crate::native::records::record! {
    pub struct FallbackDestination {
        provider: String,
        base_url: String,
        api_mode: Option<String>,
        model: Option<String>,
    }
}

crate::native::records::record! {
    pub struct CompressionFastLane {
        certified_non_reasoning: bool,
        reasoning_config: Option<std::collections::BTreeMap<String, serde_json::Value>>,
    }
}

crate::native::records::record! {
    pub struct ProfileProjection {
        body: std::collections::BTreeMap<String, serde_json::Value>,
        reasoning_extra: std::collections::BTreeMap<String, serde_json::Value>,
        top_level: std::collections::BTreeMap<String, serde_json::Value>,
        handles_reasoning: bool,
        messages_wire: bool => false,
    }
}

crate::native::records::record! {
    pub struct ResolvedAuxRoute {
        client: serde_json::Value,
        final_model: Option<String>,
        resolved_provider: String,
        effective_provider: String,
    }
}

crate::native::records::record! {
    pub struct PreparedAuxRequest {
        client: serde_json::Value,
        final_model: Option<String>,
        kwargs: std::collections::BTreeMap<String, serde_json::Value>,
        resolved_provider: String,
        request_provider: String,
        resolved_model: Option<String>,
        resolved_base_url: Option<String>,
        resolved_api_key: Option<String>,
        resolved_api_mode: Option<String>,
        effective_timeout: f64,
        effective_extra_body: std::collections::BTreeMap<String, serde_json::Value>,
        base_info: String,
    }
}

crate::native::records::record! {
    pub struct LadderStep {
        kind: String,
        args: Vec<serde_json::Value>,
    }
}

crate::native::records::record! {
    pub struct LadderRoute {
        client: serde_json::Value,
        task: Option<String>,
        tag: String,
        async_mode: bool,
        base_info: String,
        resolved_provider: String,
        resolved_model: Option<String>,
        resolved_base_url: Option<String>,
        resolved_api_key: Option<String>,
        resolved_api_mode: Option<String>,
        final_model: Option<String>,
        main_runtime: Option<std::collections::BTreeMap<String, serde_json::Value>>,
        route_info: Option<std::collections::BTreeMap<String, String>>,
        timeout: Option<f64>,
    }
}

#[cfg(test)]
mod provider_limit_tests {
    use super::*;
    #[test]
    fn preserves_minimum_and_reserve() {
        for (raw, want) in [
            ("576", 512),
            ("577", 513),
            ("1,024", 960),
            ("1024", 960),
            ("1,234,567", 1234503),
        ] {
            for suffix in ["", " tokens.", ", please retry", "."] {
                assert_eq!(
                    affordable_max_tokens_from_error(&format!("You CAN ONLY AFFORD {raw}{suffix}")),
                    Some(want),
                    "{raw}{suffix}"
                );
            }
        }
    }
    #[test]
    fn rejects_non_integral_unusable_or_unrelated_amounts() {
        for raw in [
            "",
            "one",
            "0",
            "64",
            "575",
            "-1024",
            "1,23",
            "1234,567",
            "1,234,56",
            "1024.2",
            "1024e3",
            "1024tokens",
            "18446744073709551616",
        ] {
            assert_eq!(
                affordable_max_tokens_from_error(&format!("can only afford {raw}")),
                None,
                "{raw}"
            );
        }
        for raw in [
            "can afford 1000",
            "can only afford1000",
            "requested 1024",
            "balance is 1500",
        ] {
            assert_eq!(affordable_max_tokens_from_error(raw), None);
        }
    }
}
