//! Local model assignments must not transfer a credential to another route.
use super::{
    model_normalize::normalize_model_for_provider, models_validate::validate_requested_model,
    route_identity::normalize_route_base_url,
};
use crate::providers::base::{contains_secrets, hostname};
use serde_json::{json, Value};

pub fn entry_points_elsewhere(entry: &Value, base_url: &str) -> bool {
    let endpoint = |s: &str| normalize_route_base_url(s.trim().trim_end_matches('/'));
    entry.is_object()
        && endpoint(entry["base_url"].as_str().unwrap_or_default()) != endpoint(base_url)
}

pub fn is_explicit_custom_endpoint(provider: &str, url: &str) -> bool {
    matches!(
        provider.trim().to_ascii_lowercase().as_str(),
        "custom" | "local"
    ) && !url.trim().is_empty()
}

pub fn normalize_main_model_assignment(provider: &str, model: &str) -> (String, String) {
    let provider = provider.trim().to_ascii_lowercase();
    let model = if provider == "custom" || provider.starts_with("custom:") {
        model.trim().to_owned()
    } else {
        normalize_model_for_provider(model, &provider)
    };
    (provider, model)
}

pub fn validated_main_model_selection(
    provider: &str,
    model: &str,
    url: Option<&str>,
    catalog: &[String],
    authoritative: bool,
) -> Result<(String, String), String> {
    let (provider, model) = normalize_main_model_assignment(provider, model);
    if let Some(url) = url.map(str::trim).filter(|s| !s.is_empty()) {
        if url.contains(['?', '#', '@']) || hostname(url).is_none() {
            return Err("Invalid or credential-bearing endpoint".into());
        }
    }
    let verdict = validate_requested_model(&model, &provider, url, catalog, authoritative);
    if !verdict.accepted || !verdict.persist {
        return Err(verdict.message.unwrap_or("Model assignment refused").into());
    }
    Ok((provider, model))
}

pub fn apply_inherited_model_assignment(
    current: &Value,
    inherited: &Value,
) -> Result<Value, String> {
    let url = inherited["base_url"].as_str().unwrap_or_default().trim();
    let (provider, model) = validated_main_model_selection(
        inherited["provider"].as_str().unwrap_or_default(),
        inherited["default"].as_str().unwrap_or_default(),
        Some(url),
        &[],
        false,
    )?;
    let mut selected = json!({"provider":provider,"default":model});
    if !url.is_empty() {
        selected["base_url"] = json!(url);
        if current["provider"] == selected["provider"]
            && !entry_points_elsewhere(current, url)
            && current["context_length"].is_u64()
        {
            selected["context_length"] = current["context_length"].clone();
        }
    }
    if let Some(mode) = inherited["api_mode"].as_str().filter(|s| !s.is_empty()) {
        selected["api_mode"] = json!(mode);
    }
    if contains_secrets(&selected) {
        return Err("Invalid inherited settings".into());
    }
    Ok(selected)
}

crate::hermes_cli::config::readers! {
    Cfg {
        providers,
    }
    CurCfg {
        provider => "",
    }
    ModelCfg {
        provider,
        default,
        base_url,
    }
}

crate::native::failure::named! {
    ModelAssignmentRejected: ["ValueError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        base_url || "",
    }
    ModelCfg {
        base_url || "",
        default_field ["default"] || "",
        provider || "",
    }
}

crate::native::inputs::required! {
    Inherited {
        default_field ["default"],
        provider,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Current {
        base_url ["base_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        providers,
    }
    CurCfg {
        provider => "",
    }
    Inherited {
        api_mode || "",
        base_url || "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inheritance_is_bound_to_the_endpoint() {
        let before =
            json!({"provider":"custom","base_url":"https://example.org/a","context_length":42});
        let mut next = json!({"provider":"custom","default":"org/x","base_url":"https://example.org/a/","key_env":"IGNORE"});
        let same = apply_inherited_model_assignment(&before, &next).unwrap();
        assert!(same.get("key_env").is_none());
        assert_eq!(same["context_length"], 42);
        next["base_url"] = json!("https://example.org/b");
        assert!(apply_inherited_model_assignment(&before, &next)
            .unwrap()
            .get("context_length")
            .is_none());
    }

    #[test]
    fn no_implicit_provider_or_credential_route() {
        assert!(validated_main_model_selection("unknown", "org/m", None, &[], false).is_err());
        assert!(validated_main_model_selection(
            "custom",
            "m",
            Some("https://a@host.org"),
            &[],
            false
        )
        .is_err());
    }
}
