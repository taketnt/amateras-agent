//! Local model validation. The host supplies a catalog for this exact endpoint.
use crate::providers::{base::hostname, ADOPTED_PROVIDERS};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub accepted: bool,
    pub persist: bool,
    pub recognized: bool,
    pub message: Option<&'static str>,
}

fn verdict(accepted: bool, recognized: bool, message: Option<&'static str>) -> Verdict {
    Verdict {
        accepted,
        persist: accepted,
        recognized,
        message,
    }
}

fn reject(reason: &'static str) -> Verdict {
    verdict(false, false, Some(reason))
}

pub fn provider_allows_model_whitespace(provider: &str, base_url: Option<&str>) -> bool {
    if provider == "custom" || provider.starts_with("custom:") {
        return true;
    }
    let Some(host) = base_url.and_then(hostname) else {
        return false;
    };
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return ip.is_loopback()
            || ip.is_unspecified()
            || matches!(ip, std::net::IpAddr::V4(v4) if v4.is_private());
    }
    !host.contains('.')
        || [
            ".localhost",
            ".local",
            ".lan",
            ".internal",
            ".home",
            ".localdomain",
        ]
        .iter()
        .any(|suffix| host.ends_with(*suffix))
}

pub fn offered_model_ids<'a>(ids: &'a [String], provider: &str, url: Option<&str>) -> Vec<&'a str> {
    let spaces = provider_allows_model_whitespace(provider, url);
    ids.iter()
        .map(|s| s.trim())
        .filter(|id| {
            !id.is_empty()
                && !id.chars().any(char::is_control)
                && (spaces || !id.chars().any(char::is_whitespace))
        })
        .collect()
}

pub fn validate_requested_model(
    input: &str,
    provider: &str,
    url: Option<&str>,
    catalog: &[String],
    authoritative: bool,
) -> Verdict {
    let name = input.trim();
    if !ADOPTED_PROVIDERS.contains(&provider) {
        return reject("Select a supported provider");
    }
    if name.is_empty() || name.chars().any(char::is_control) {
        return reject("Invalid model identifier");
    }
    if name.chars().any(char::is_whitespace) && !provider_allows_model_whitespace(provider, url) {
        return reject("Model identifiers on this route cannot contain whitespace");
    }
    let host = url.and_then(hostname);
    let openrouter = host.as_deref() == Some("openrouter.ai")
        || (provider == "openrouter" && url.unwrap_or_default().is_empty());
    let mut lookup = name;
    if openrouter {
        if let Some((base, slug)) = name.split_once("@preset/") {
            if slug.is_empty()
                || !slug
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
            {
                return reject("Invalid OpenRouter preset");
            }
            if base.is_empty() {
                return verdict(true, false, None);
            }
            lookup = base;
        }
    }
    let matches = |id: &str| {
        catalog.iter().any(|s| {
            if authoritative {
                s == id
            } else {
                s.eq_ignore_ascii_case(id)
            }
        })
    };
    if matches(lookup) {
        return verdict(true, true, None);
    }
    if openrouter {
        if let Some((base, suffix)) = lookup.rsplit_once(':') {
            if matches!(
                suffix.to_ascii_lowercase().as_str(),
                "nitro" | "floor" | "exacto" | "online"
            ) && matches(base)
            {
                return verdict(true, true, None);
            }
        }
    }
    if provider == "openai-codex" {
        let lower = lookup.to_ascii_lowercase();
        if lower.ends_with("-900k") && !catalog.is_empty() {
            return reject("Large-context model must be listed in the selected catalog");
        }
        if !catalog.is_empty()
            && !["gpt-", "codex-", "o1", "o3", "o4"]
                .iter()
                .any(|p| lower.starts_with(*p))
        {
            return reject("Model does not match the selected Codex family");
        }
    }
    if authoritative && !catalog.is_empty() {
        return reject("Model missing from the provider catalog");
    }
    verdict(true, false, Some("Model not verified in the local catalog"))
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Match {
        exact: bool => false,
        suggestion_text: String => "",
    }
}

crate::native::records::record! {
    pub struct Request {
        requested: String,
        lookup: String,
        provider: Option<String>,
        normalized: String,
        api_key: Option<String>,
        base_url: Option<String>,
        api_mode: Option<String>,
        headers: Option<std::collections::BTreeMap<String, String>>,
    }
}

pub fn lookup_static_labels(key: &str) -> Option<&'static str> {
    match key {
        "openai-codex" => Some("OpenAI Codex"),
        "xai-oauth" => Some("xAI Grok OAuth (SuperGrok / Premium+)"),
        _ => None,
    }
}

pub fn matches_self_hosted_providers(value: &str) -> bool {
    matches!(
        value,
        "lmstudio" | "ollama" | "local" | "vllm" | "llamacpp" | "llama.cpp" | "llama-cpp"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        api_url,
        base_url,
        featured_models,
        models,
        slug,
        total_models,
    }
}

crate::native::inputs::required! {
    Cfg {
        presets,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Row {
        api_url_or_base_url ["api_url", "base_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Probe {
        models,
        probed_url,
        resolved_base_url,
        suggested_base_url,
        used_fallback,
    }
}

crate::native::inputs::assign! {
    Row {
        set_featured_models ["featured_models"],
        set_models ["models"],
        set_total_models ["total_models"],
    }
}

crate::native::inputs::checks! {
    Probe {
        has_suggested_base_url ["suggested_base_url"] truthy,
        has_used_fallback ["used_fallback"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_variants_and_authoritative_listing() {
        let check =
            |name| validate_requested_model(name, "openrouter", None, &["org/m".into()], true);
        assert!(check("org/m:nitro@preset/my_1").recognized);
        assert!(!check("org/m:unknown").accepted);
        assert!(!check("@preset/a@preset/b").persist);
        assert!(check("@preset/private").accepted);
        assert!(!check("@preset/private").recognized);
    }

    #[test]
    fn local_names_and_hidden_codex_slugs() {
        let ids = ["A B".into(), "m".into()];
        assert_eq!(offered_model_ids(&ids, "custom", None), vec!["A B", "m"]);
        assert_eq!(offered_model_ids(&ids, "anthropic", None), vec!["m"]);
        let check = |id| validate_requested_model(id, "openai-codex", None, &ids, false);
        assert!(check("gpt-hidden").accepted);
        assert!(!check("other-family").accepted);
        assert!(!check("gpt-5.5-900k").persist);
    }
}
