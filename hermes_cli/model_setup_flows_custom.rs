//! Custom and named endpoints from a local selection and optional catalog snapshot.
use super::{
    model_setup::SetupHost,
    model_setup_flows_common::{ensure_dict_section, field, finish_model, pick_model_or_prompt},
};
use crate::{
    agent::auxiliary_custom_credentials::valid_endpoint, providers::base::hostname,
    utils::urls::same_base_url_origin,
};
use serde_json::{json, Value};

pub fn parse_context_length(input: &str) -> Option<u64> {
    input
        .trim()
        .replace(',', "")
        .replace(['k', 'K'], "000")
        .parse()
        .ok()
        .filter(|n| *n > 0)
}

pub fn configured_model_ids(models: &Value) -> Vec<String> {
    match models {
        Value::Object(map) => map
            .keys()
            .filter(|key| {
                !key.trim().is_empty()
                    && !matches!(
                        key.as_str(),
                        "__explicit_model_allowlist__" | "__discovered_model_catalog__"
                    )
            })
            .cloned()
            .collect(),
        Value::Array(rows) => rows
            .iter()
            .filter_map(|v| {
                let id = v.as_str().map(str::trim).unwrap_or_else(|| {
                    let id = field(v, "id");
                    if id.is_empty() {
                        field(v, "model")
                    } else {
                        id
                    }
                });
                (!id.is_empty()).then(|| id.to_owned())
            })
            .collect(),
        Value::String(s) if !s.trim().is_empty() => vec![s.trim().into()],
        _ => Vec::new(),
    }
}

fn pinned(info: &Value) -> bool {
    let models = &info["models"];
    let discover = &info["discover_models"];
    discover == false
        || discover == 0
        || matches!(
            field(info, "discover_models").to_lowercase().as_str(),
            "false" | "no" | "0"
        )
        || models["__explicit_model_allowlist__"] == true
        || (info["models_discovered"] != true
            && (models.is_array() || models.is_string())
            && !configured_model_ids(models).is_empty())
}

/// None is unavailable. An observed empty native catalog is authoritative.
pub fn discover_named_custom_models(
    info: &Value,
    live: Option<&[String]>,
    native: bool,
) -> (Vec<String>, bool) {
    let mut configured = configured_model_ids(&info["models"]);
    if pinned(info) {
        if configured.is_empty() && !field(info, "model").is_empty() {
            configured.push(field(info, "model").into());
        }
        return (configured, false);
    }
    match live {
        Some([]) if native => (Vec::new(), true),
        Some(rows) if !rows.is_empty() => (rows.to_vec(), false),
        _ => (configured, false),
    }
}

pub fn pick_detected_model(models: &[String], answer: Option<&str>) -> Option<String> {
    let input = answer?.trim();
    if let [only] = models {
        match input.to_ascii_lowercase().as_str() {
            "" | "y" | "yes" => return Some(only.clone()),
            "n" | "no" => return None,
            _ => {}
        }
    }
    pick_model_or_prompt(models, input, "")
}

pub fn effective_endpoint(
    entered: &str,
    append_v1: bool,
    verified_fallback: Option<&str>,
) -> Result<String, String> {
    let mut url = entered.trim().trim_end_matches('/').to_owned();
    if !valid_endpoint(&url) {
        return Err("Invalid custom endpoint".into());
    }
    if append_v1 && !url.to_ascii_lowercase().ends_with("/v1") {
        url.push_str("/v1");
    }
    if let Some(resolved) = verified_fallback {
        let candidate = resolved.trim().trim_end_matches('/');
        if !valid_endpoint(candidate) || !same_base_url_origin(&url, candidate) {
            return Err("Endpoint origin changed".into());
        }
        url = candidate.to_owned();
    }
    Ok(url)
}

fn transport(mode: &str) -> Result<Option<&'static str>, String> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "" | "auto" | "auto-detect" => Ok(None),
        "chat_completions" => Ok(Some("chat_completions")),
        "codex_responses" => Ok(Some("codex_responses")),
        "anthropic_messages" => Ok(Some("anthropic_messages")),
        _ => Err("Unsupported endpoint transport".into()),
    }
}

fn save_endpoint(
    cfg: &mut Value,
    url: &str,
    display_name: &str,
    model: &str,
    mode: Option<&str>,
    context: Option<u64>,
) -> Result<(), String> {
    if cfg["custom_providers"].is_null() {
        cfg["custom_providers"] = json!([]);
    }
    let entries = cfg["custom_providers"]
        .as_array_mut()
        .ok_or("Invalid custom provider list")?;
    let existing = entries
        .iter()
        .position(|row| field(row, "base_url").trim_end_matches('/') == url);
    let idx = existing.unwrap_or_else(|| {
        entries.push(json!({"name":display_name, "base_url":url}));
        entries.len() - 1
    });
    let row = &mut entries[idx];
    let fields = row.as_object_mut().ok_or("Invalid provider entry")?;
    if let Some(mode) = mode {
        fields.insert("api_mode".into(), mode.into());
    } else {
        fields.remove("api_mode");
    }
    if !model.is_empty() {
        row["model"] = model.into();
        if let Some(length) = context.filter(|n| *n > 0) {
            if row["models"].is_array() || row["models"].is_string() {
                return Err("Cannot overwrite a configured model allowlist".into());
            }
            ensure_dict_section(row, "models")?[model] = json!({"context_length":length});
        }
    }
    Ok(())
}

pub fn model_flow_custom(
    host: &mut impl SetupHost,
    endpoint: &str,
    display_name: &str,
    selected: &str,
    api_mode: &str,
    context_length: &str,
) -> Result<Value, String> {
    let url = effective_endpoint(endpoint, false, None)?;
    let name = if display_name.trim().is_empty() {
        hostname(&url).ok_or("Invalid endpoint host")?
    } else {
        display_name.trim().to_owned()
    };
    if name.chars().any(char::is_control) {
        return Err("Invalid display name".into());
    }
    let selected = selected.trim();
    let mode = transport(api_mode)?;
    let length = parse_context_length(context_length);
    if selected.is_empty() {
        let mut cfg = host.load_config()?;
        if !cfg.is_object() {
            return Err("Invalid configuration".into());
        }
        save_endpoint(&mut cfg, &url, &name, "", mode, None)?;
        host.save_config(&cfg)?;
        host.deactivate_provider()?;
        return Ok(Value::Null);
    }
    finish_model(host, selected, "custom", Some(&url), mode, |cfg| {
        save_endpoint(cfg, &url, &name, selected, mode, length)
    })
}

pub fn model_flow_named_custom(
    host: &mut impl SetupHost,
    info: &Value,
    selected: &str,
) -> Result<Value, String> {
    let url = effective_endpoint(field(info, "base_url"), false, None)?;
    let selected = selected.trim();
    let mode = transport(field(info, "api_mode"))?;
    let key = field(info, "provider_key");
    let (allowed, _) = discover_named_custom_models(info, None, false);
    if pinned(info) && !allowed.is_empty() && !allowed.iter().any(|id| id == selected) {
        return Err("Model is outside the configured catalog".into());
    }
    finish_model(host, selected, "custom", Some(&url), mode, |cfg| {
        if key.is_empty() {
            return save_endpoint(cfg, &url, field(info, "name"), selected, mode, None);
        }
        let entry = cfg
            .get_mut("providers")
            .and_then(|v| v.get_mut(key))
            .filter(|v| v.is_object())
            .ok_or("Named provider not configured")?;
        if field(entry, "base_url").trim_end_matches('/') != url {
            return Err("Provider endpoint changed during selection".into());
        }
        if pinned(entry) {
            let (current, _) = discover_named_custom_models(entry, None, false);
            if !current.is_empty() && !current.iter().any(|id| id == selected) {
                return Err("Model no longer available".into());
            }
        }
        entry["default_model"] = selected.into();
        Ok(())
    })
}

crate::hermes_cli::config::readers! {
    Config {
        model,
    }
    CurrentModelCfg {
        api_mode,
    }
    Cfg {
        providers,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        id,
        model || "",
    }
    Model {
        base_url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    CurrentModelCfg {
        api_mode || "",
    }
    ProviderInfo {
        api_mode => "",
        discover_models => true,
        model => "",
        models => {},
    }
}

crate::native::inputs::required! {
    Probe {
        resolved_base_url,
    }
    ProviderInfo {
        base_url,
        name,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        id_or_model ["id", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        providers,
    }
    Config {
        model,
    }
    Probe {
        probed_url,
        resolved_base_url,
        suggested_base_url,
        used_fallback,
    }
    ProviderEntry {
        key_env => "",
    }
    ProviderInfo {
        key_cmd => "",
        key_env => "",
        provider_key || "",
    }
}

crate::native::inputs::edits! {
    Model {
        pop_api remove ["api"] => null,
        pop_api_mode remove ["api_mode"] => null,
        pop_base_url remove ["base_url"] => null,
        pop_key_env remove ["key_env"] => null,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_providers ["providers"],
    }
    Config {
        set_model ["model"],
    }
    FetchKwargs {
        set_api_mode ["api_mode"],
    }
    Model {
        set_api_mode ["api_mode"],
        set_base_url ["base_url"],
        set_provider ["provider"],
    }
    ProviderEntry {
        set_default_model ["default_model"],
        set_key_env ["key_env"],
    }
}

crate::native::inputs::checks! {
    Probe {
        has_resolved_base_url ["resolved_base_url"] truthy,
        has_used_fallback ["used_fallback"] truthy,
        models_is_not_null ["models"] ne => null,
    }
}

crate::native::inputs::normalized! {
    CurrentModelCfg {
        api_mode_strip ["api_mode"] trim true true => "",
    }
    Entry {
        model_strip ["model"] trim false true => "",
    }
    ProviderInfo {
        provider_key_strip ["provider_key"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::super::model_setup_flows_common::tests::Host;
    use super::*;

    #[test]
    fn local_endpoint_and_origin_guard() {
        let root = "http://127.0.0.1:11434";
        assert_eq!(
            effective_endpoint(root, true, None).unwrap(),
            format!("{root}/v1")
        );
        assert!(effective_endpoint(root, false, Some("https://other.invalid/v1")).is_err());
        assert!(effective_endpoint("https://user@other.invalid", false, None).is_err());
        assert_eq!(parse_context_length("128K"), Some(128000));
        assert_eq!(parse_context_length("0"), None);
    }

    #[test]
    fn explicit_catalog_precedes_live_metadata() {
        let info = json!({"models":[{"id":"a"},{"model":"b"}]});
        assert_eq!(
            discover_named_custom_models(&info, Some(&[]), true).0,
            vec!["a", "b"]
        );
        let metadata = json!({"models":{"a":{"context_length":3}}});
        assert!(discover_named_custom_models(&metadata, Some(&[]), true).1);
    }

    #[test]
    fn changing_endpoint_removes_credentials_and_deduplicates() {
        let mut host = Host(
            json!({"model":{"provider":"custom","api_key":"old","base_url":"https://old.invalid"}}),
            0,
        );
        for url in ["https://new.invalid/v1/", "https://new.invalid/v1"] {
            let row = model_flow_custom(&mut host, url, "test", "m", "", "16k").unwrap();
            assert!(row.get("api_key").is_none());
        }
        assert_eq!(host.0["custom_providers"].as_array().unwrap().len(), 1);
        assert_eq!(
            host.0["custom_providers"][0]["models"]["m"]["context_length"],
            16000
        );
    }
}
