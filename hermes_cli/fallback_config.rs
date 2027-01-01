//! Ordered local fallback declarations. Runtime routes contain no credentials.
use crate::{agent::auxiliary_custom_credentials::valid_endpoint, providers::ADOPTED_PROVIDERS};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(super) fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default().trim()
}

pub(super) fn identity(row: &Value) -> (String, String, String) {
    (
        field(row, "provider").to_ascii_lowercase(),
        field(row, "model").to_lowercase(),
        field(row, "base_url").trim_end_matches('/').to_lowercase(),
    )
}

pub(super) fn route(row: &Value) -> Result<Value, &'static str> {
    let provider = field(row, "provider").to_ascii_lowercase();
    let model = field(row, "model");
    if !row.is_object() {
        return Err("expected a {provider, model} mapping");
    }
    if provider.is_empty() || model.is_empty() {
        return Err("missing provider or model");
    }
    if !ADOPTED_PROVIDERS.contains(&provider.as_str()) {
        return Err("unsupported provider");
    }
    if model.chars().any(char::is_control) || model.contains("://") {
        return Err("invalid model");
    }
    let url = field(row, "base_url").trim_end_matches('/');
    if row
        .get("base_url")
        .is_some_and(|v| !v.is_null() && !v.is_string())
        || (!field(row, "base_url").is_empty() && !valid_endpoint(url))
    {
        return Err("invalid endpoint");
    }
    let mut result = json!({"provider":provider, "model":model});
    if !url.is_empty() {
        result["base_url"] = url.into();
    }
    let mode = field(row, "api_mode");
    if !mode.is_empty() {
        if !mode
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return Err("invalid API mode");
        }
        result["api_mode"] = mode.into();
    }
    Ok(result)
}

pub(super) fn declarations(config: &Value) -> (Vec<Value>, Vec<String>) {
    let mut seen = BTreeSet::new();
    let mut chain = Vec::new();
    let mut dropped = Vec::new();
    for key in ["fallback_providers", "fallback_model"] {
        let source = &config[key];
        let rows = source
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(source));
        for (index, row) in rows.iter().enumerate() {
            if row.is_null()
                || row.as_object().is_some_and(|m| m.is_empty())
                || row.as_str().is_some_and(|s| s.trim().is_empty())
            {
                continue;
            }
            match route(row) {
                Ok(clean) if seen.insert(identity(&clean)) => {
                    let mut original = row.clone();
                    for (k, v) in clean.as_object().expect("validated route") {
                        original[k.as_str()] = v.clone();
                    }
                    chain.push(original);
                }
                Ok(_) => {}
                Err(reason) => {
                    let location = if source.is_array() {
                        format!("{key}[{index}]")
                    } else {
                        key.to_string()
                    };
                    dropped.push(format!("{location}: {reason}"));
                }
            }
        }
    }
    (chain, dropped)
}

pub fn describe_dropped_fallback_entries(config: &Value) -> Vec<String> {
    declarations(config).1
}

pub fn get_fallback_chain(config: &Value) -> Vec<Value> {
    declarations(config)
        .0
        .iter()
        .filter_map(|v| route(v).ok())
        .collect()
}

pub fn fallback_entry_runtime_kwargs(entry: &Value) -> Option<Value> {
    let clean = route(entry).ok()?;
    let mut args = json!({"requested":clean["provider"],"target_model":clean["model"]});
    if let Some(url) = clean.get("base_url") {
        args["explicit_base_url"] = url.clone();
    }
    Some(args)
}

pub fn effective_runtime_provider(entry: &Value, runtime: &Value) -> String {
    let resolved = field(runtime, "provider");
    let requested = field(runtime, "requested_provider");
    let requested = if requested.is_empty() {
        field(entry, "provider")
    } else {
        requested
    };
    if resolved.eq_ignore_ascii_case("custom") && !requested.is_empty() {
        requested.to_owned()
    } else {
        resolved.to_owned()
    }
}

pub fn pre_agent_fallback_notice(primary: &Value, fallback: &Value) -> String {
    let label = |row: &Value, default: &str| {
        let name = [field(row, "provider"), field(row, "model")]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        if name.is_empty() {
            default.to_owned()
        } else {
            name
        }
    };
    format!(
        "⚠️ Provider fallback: {} unavailable; using {} for this response.",
        label(primary, "primary"),
        label(fallback, "fallback")
    )
}

pub fn apply_fallback_chain_to_agent(agent: &mut Value, chain: &[Value], now: f64) {
    let active = agent["_fallback_activated"] == true;
    if !agent.is_object()
        || (active && agent["_rate_limited_until"].as_f64().unwrap_or_default() > now)
    {
        return;
    }
    let rows = get_fallback_chain(&json!({"fallback_providers":chain}));
    if agent["_fallback_chain"].as_array() != Some(&rows) {
        match agent.get_mut("_unavailable_fallback_keys") {
            Some(Value::Array(a)) => a.clear(),
            Some(Value::Object(m)) => m.clear(),
            _ => {}
        }
    }
    if !active {
        agent["_fallback_index"] = 0.into();
    }
    agent["_fallback_model"] = rows.first().cloned().unwrap_or_default();
    agent["_fallback_chain"] = Value::Array(rows);
}

pub fn scoped_fallback_chain(
    inherited: &[Value],
    declared: &Value,
    pinned: bool,
) -> Option<Vec<Value>> {
    if declared.as_array().is_some_and(Vec::is_empty) {
        return None;
    }
    let mut rows = get_fallback_chain(&json!({"fallback_providers":declared}));
    if rows.is_empty() && !pinned {
        rows = get_fallback_chain(&json!({"fallback_providers":inherited}));
    }
    (!rows.is_empty()).then_some(rows)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url,
        model || "",
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        provider || "",
        requested_provider,
    }
}

crate::native::inputs::required! {
    Entry {
        base_url,
    }
    Runtime {
        provider,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        key_env,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_explicit_base_url ["explicit_base_url"],
    }
    Normalized {
        set_base_url ["base_url"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_base_url ["base_url"] truthy,
    }
}

crate::native::inputs::normalized! {
    Entry {
        base_url_lower ["base_url"] lower false false,
        model_strip ["model"] trim true true => "",
        model_strip_lower ["model"] trim_lower true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    Runtime {
        provider_strip ["provider"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_is_appended_without_duplicates_or_secrets() {
        let config = json!({"fallback_providers":[null,{"provider":" Custom ","model":" m ","api_key":"hidden"},"hidden"],
            "fallback_model":[{"provider":"custom","model":"M"},{"provider":"unknown","model":"x"}]});
        assert_eq!(
            get_fallback_chain(&config),
            vec![json!({"provider":"custom","model":"m"})]
        );
        let errors = describe_dropped_fallback_entries(&config);
        assert_eq!(errors.len(), 2);
        assert!(!errors.join("").contains("hidden"));
    }

    #[test]
    fn active_cooldown_keeps_previous_route() {
        let mut agent =
            json!({"_fallback_activated":true,"_rate_limited_until":10,"_fallback_index":2});
        apply_fallback_chain_to_agent(&mut agent, &[], 9.0);
        assert!(agent.get("_fallback_chain").is_none());
        apply_fallback_chain_to_agent(&mut agent, &[], 10.0);
        assert_eq!(agent["_fallback_chain"], json!([]));
        assert_eq!(agent["_fallback_index"], 2);
    }
}
