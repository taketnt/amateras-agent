//! Local model selection only. Saving requires the caller's profile lock.
use super::{
    model_data_policy_guard::data_training_warning, model_retirement::model_retirement,
    model_switch_providers::approved_provider,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn declared_model_ids(value: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    let mut add = |raw: &str| {
        let id = raw.trim();
        if !id.is_empty() && seen.insert(id.to_lowercase()) {
            ids.push(id.to_owned());
        }
    };
    match value {
        Value::String(s) => add(s),
        Value::Array(items) => {
            for item in items {
                if let Some(name) = item
                    .as_str()
                    .or_else(|| item["id"].as_str().filter(|s| !s.trim().is_empty()))
                    .or_else(|| item["name"].as_str())
                {
                    add(name);
                }
            }
        }
        Value::Object(map) => {
            for name in map.keys() {
                if !matches!(
                    name.as_str(),
                    "__explicit_model_allowlist__" | "__discovered_model_catalog__"
                ) {
                    add(name);
                }
            }
        }
        _ => (),
    }
    ids
}

pub fn entry_models_discovered(entry: &Value) -> bool {
    entry["models_discovered"] == true || entry["models"]["__discovered_model_catalog__"] == true
}

pub fn models_config_is_allowlist(value: &Value, discovered: bool) -> bool {
    !discovered && (value.is_string() || value.is_array()) && !declared_model_ids(value).is_empty()
}

#[derive(Default, Debug, PartialEq)]
pub struct ModelSwitchRequest {
    pub target: String,
    pub explicit_provider: String,
    pub reasoning_effort: String,
    pub is_global: bool,
    pub is_session: bool,
    pub is_once: bool,
    pub force_refresh: bool,
    pub errors: Vec<&'static str>,
}

impl ModelSwitchRequest {
    pub fn scope(&self) -> &'static str {
        if self.is_once {
            "once"
        } else if self.is_session {
            "session"
        } else if self.is_global {
            "global"
        } else {
            "default"
        }
    }
    pub fn is_reset(&self) -> bool {
        self.target.eq_ignore_ascii_case("reset") && self.errors.is_empty()
    }
    pub fn persist(&self, config: &Value) -> bool {
        if !self.errors.is_empty() || self.is_once || self.is_session {
            return false;
        }
        let model = &config["model"];
        self.is_global
            || model.is_null()
            || model == ""
            || model["persist_switch_by_default"] == true
            || model.is_object()
                && ["provider", "default"]
                    .iter()
                    .all(|k| model[*k].is_null() || model[*k] == "")
    }
}

pub fn parse_model_switch_args(raw: &str) -> ModelSwitchRequest {
    let mut request = ModelSwitchRequest::default();
    let mut targets = vec![];
    let mut words = raw.split_whitespace();
    while let Some(word) = words.next() {
        let flag = word
            .strip_prefix("--")
            .or_else(|| word.strip_prefix(['‒', '–', '—', '―']));
        match flag {
            Some("global") => request.is_global = true,
            Some("session") => request.is_session = true,
            Some("once") => request.is_once = true,
            Some("refresh") => request.force_refresh = true,
            Some("provider" | "reasoning") => {
                if let Some(value) = words.next() {
                    if flag == Some("provider") {
                        request.explicit_provider = value.into();
                    } else {
                        request.reasoning_effort = value.into();
                    }
                } else {
                    targets.push(word);
                }
            }
            _ => targets.push(word),
        }
    }
    request.target = targets.join(" ");
    if request.is_once && request.is_global {
        request.errors.push("once_with_global");
    }
    if request.is_once && request.target.is_empty() && request.explicit_provider.is_empty() {
        request.errors.push("once_requires_target");
    }
    if !matches!(
        request.reasoning_effort.to_ascii_lowercase().as_str(),
        "" | "none"
            | "minimal"
            | "low"
            | "medium"
            | "high"
            | "xhigh"
            | "max"
            | "ultra"
            | "persistent"
    ) {
        request.errors.push("bad_reasoning");
    }
    if request.target.eq_ignore_ascii_case("reset")
        && (request.scope() != "default"
            || !request.explicit_provider.is_empty()
            || !request.reasoning_effort.is_empty())
    {
        request.errors.push("reset_with_flags");
    }
    request
}

pub fn resolve_effective_model<'a>(
    session: &'a Value,
    channel: &'a Value,
    global: &'a Value,
) -> &'a str {
    [session, channel, global]
        .into_iter()
        .filter_map(|v| v.as_str().or_else(|| v["model"].as_str()))
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

const ROUTE_FIELDS: &[&str] = &[
    "api_key",
    "api",
    "key_env",
    "api_key_env",
    "key_cmd",
    "api_key_cmd",
    "api_key_command",
    "token",
    "access_token",
    "refresh_token",
    "bearer_token",
    "auth_token",
    "auth",
    "oauth",
    "credentials",
    "credential",
    "credential_id",
    "credential_pool",
    "headers",
    "extra_headers",
    "default_headers",
    "request_headers",
    "http_headers",
    "base_url",
    "api_base",
    "api_mode",
    "transport",
    "endpoint",
    "url",
    "api_url",
    "api_version",
    "azure_endpoint",
    "deployment",
    "region",
    "project_id",
];

/// Validate first, then replace only the selection and stale route-bound fields.
/// Never consult a credential store or populate the new provider from the old route.
pub fn select_model(config: &mut Value, provider: &str, model: &str) -> Result<(), String> {
    let provider = approved_provider(provider).ok_or("unsupported provider")?;
    let model = model.trim();
    if model.is_empty()
        || model.len() > 512
        || model.contains("://")
        || model.contains(['?', '#', '@', '\\', ','])
        || model.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("invalid model identifier".into());
    }
    if !config.is_object()
        || !(config["model"].is_object()
            || config["model"].is_string()
            || config["model"].is_null())
    {
        return Err("invalid model configuration".into());
    }
    let entry = &config["providers"][provider];
    if entry["enabled"] == false || entry["disabled"] == true {
        return Err("provider disabled".into());
    }
    if models_config_is_allowlist(&entry["models"], entry_models_discovered(entry))
        && !declared_model_ids(&entry["models"])
            .iter()
            .any(|id| id.eq_ignore_ascii_case(model))
    {
        return Err("model outside provider allowlist".into());
    }
    if data_training_warning(model, Some(provider), None).is_some() {
        return Err("explicit training policy confirmation required".into());
    }
    if model_retirement(provider, model).is_some() {
        return Err("retired model".into());
    }
    let old = &config["model"];
    let route_changed = old["provider"]
        .as_str()
        .or_else(|| config["provider"].as_str())
        .is_none_or(|p| !p.trim().eq_ignore_ascii_case(provider))
        || config["provider"]
            .as_str()
            .is_some_and(|p| !p.trim().eq_ignore_ascii_case(provider));
    let old_model = old
        .as_str()
        .or_else(|| old["default"].as_str())
        .or_else(|| old["model"].as_str())
        .or_else(|| old["name"].as_str());
    let clear_pin = route_changed || old_model != Some(model);
    let root = config.as_object_mut().ok_or("invalid config")?;
    root.remove("provider");
    if clear_pin {
        root.remove("context_length");
    }
    if route_changed {
        for key in [
            "base_url",
            "api_base",
            "api_key",
            "api_key_env",
            "key_env",
            "key_cmd",
            "api_mode",
            "extra_headers",
        ] {
            root.remove(key);
        }
    }
    let section = root.entry("model").or_insert_with(|| json!({}));
    if !section.is_object() {
        *section = json!({});
    }
    let fields = section.as_object_mut().expect("model section is a mapping");
    if route_changed {
        for &key in ROUTE_FIELDS {
            fields.remove(key);
        }
    }
    if clear_pin {
        fields.remove("context_length");
    }
    fields.remove("name");
    fields.remove("model");
    fields.insert("default".into(), json!(model));
    fields.insert("provider".into(), json!(provider));
    Ok(())
}

crate::hermes_cli::config::readers! {
    Cfg {
        model => {},
        api_key => "",
        key_env,
        api_key_env,
        base_url,
        api,
        url,
        models => {},
    }
    ModelCfg {
        default,
        provider,
        persist_switch_by_default => false,
        base_url,
        model,
    }
    Config {
        model,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ModelFlagParseResult {
        model_input: String,
        explicit_provider: String => "",
        reasoning_effort: String => "",
        is_global: bool => false,
        force_refresh: bool => false,
        is_session: bool => false,
        is_once: bool => false,
    }
}

crate::native::records::record! {
    pub struct Switch {
        raw_input: String,
        current_provider: String,
        current_model: String,
        current_base_url: String,
        current_api_key: String,
        is_global: bool,
        explicit_provider: String,
        user_providers: Option<serde_json::Map<String, serde_json::Value>>,
        custom_providers: Option<Vec<serde_json::Value>>,
        new_model: String => "",
        target_provider: String => "",
        resolved_alias: String => "",
        alias_endpoint_applied: bool => false,
        provider_label: String => "",
        api_key: String => "",
        base_url: String => "",
        api_mode: String => "",
        validation_headers: serde_json::Map<String, serde_json::Value> => {},
        suppress_ollama_headers: bool => false,
        validation: serde_json::Map<String, serde_json::Value> => {},
    }
}

crate::native::records::snapshot! {
    pub struct ModelIdentity {
        vendor: String,
        family: String,
    }
}

crate::native::records::record! {
    pub struct DirectAlias {
        model: String,
        provider: String,
        base_url: String,
        api_key: String => "",
        key_env: String => "",
    }
}

crate::native::records::record! {
    pub struct StartupModelRoute {
        model: String,
        provider: String => "",
        base_url: String => "",
        api_key: String => "",
    }
}

pub fn matches_loopback_hosts(value: &str) -> bool {
    matches!(value, "localhost" | "127.0.0.1" | "::1" | "0.0.0.0")
}

pub fn lookup_bool_flags(key: &str) -> Option<&'static str> {
    match key {
        "--global" => Some("is_global"),
        "--session" => Some("is_session"),
        "--refresh" => Some("force_refresh"),
        "--once" => Some("is_once"),
        _ => None,
    }
}

pub fn lookup_value_flags(key: &str) -> Option<&'static str> {
    match key {
        "--provider" => Some("explicit_provider"),
        "--reasoning" => Some("reasoning_effort"),
        _ => None,
    }
}

pub const ORDERED_OPAQUE_MODEL_PREFIXES: &[&str] = &["ri.language-model-service..language-model."];

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        api,
        api_mode,
        model => "",
        models_discovered,
        transport,
        url,
    }
    Item {
        id,
        name,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    AliasRuntime {
        base_url => "",
    }
    ModelSection {
        provider => "",
    }
    Value {
        base_url => "",
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ModelCfg {
        context_length ["context_length"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Cfg {
        base_url_or_api_or_url ["base_url", "api", "url"],
    }
    Entry {
        api_mode_or_transport ["api_mode", "transport"],
        base_url_or_url_or_api ["base_url", "url", "api"],
    }
    ModelCfg {
        default_or_model ["default", "model"],
        default_or_provider ["default", "provider"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        api,
        base_url,
        key_env,
        model => {},
        models => {},
        url,
    }
    Config {
        model,
    }
    Entry {
        key_cmd,
        key_env,
    }
    ModelCfg {
        base_url,
        default_field ["default"],
        model,
        persist_switch_by_default => false,
    }
    Rt {
        api_mode => "",
        base_url => "",
    }
    Validation {
        accepted,
    }
    Value {
        key_env => "",
    }
}

crate::native::inputs::assign! {
    Config {
        set_model ["model"],
    }
    Updates {
        set_context_length ["context_length"] => null,
    }
}

crate::native::inputs::checks! {
    Entry {
        models_discovered_is_true ["models_discovered"] eq => true,
    }
    Validation {
        has_accepted ["accepted"] truthy,
    }
}

crate::native::inputs::normalized! {
    Entry {
        name_lower ["name"] lower false false,
        name_strip_lower ["name"] trim_lower false false => "",
        provider_key_lower ["provider_key"] lower false false,
    }
    ModelCfg {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_keeps_unrelated_fields_and_drops_old_route() {
        let mut c = json!({"display":{"bell":true},"model":{"provider":"custom","default":"abc",
            "aliases":{"old":"abc"},"api_key":"private","api_key_env":"OLD","base_url":"local",
            "key_cmd":"program","extra_headers":{"X":"private"},"context_length":1024}});
        select_model(&mut c, "anthropic", "claude-test").unwrap();
        assert_eq!(
            c,
            json!({"display":{"bell":true},"model":{"provider":"anthropic","default":"claude-test","aliases":{"old":"abc"}}})
        );
    }

    #[test]
    fn invalid_switch_is_atomic_and_same_route_preserves_context() {
        let mut c = json!({"model":{"provider":"custom","default":"a","base_url":"local","context_length":8192}});
        let original = c.clone();
        assert!(select_model(&mut c, "unknown", "a").is_err());
        assert!(select_model(&mut c, "custom", "https://invalid").is_err());
        select_model(&mut c, "custom", "a").unwrap();
        assert_eq!(c, original);
        select_model(&mut c, "custom", "b").unwrap();
        assert!(c["model"].get("context_length").is_none());
        assert_eq!(c["model"]["base_url"], "local");
    }

    #[test]
    fn flags_and_model_ids() {
        assert_eq!(
            parse_model_switch_args("—once --global a").errors,
            ["once_with_global"]
        );
        assert!(parse_model_switch_args("reset --session")
            .errors
            .contains(&"reset_with_flags"));
        assert_eq!(
            declared_model_ids(&json!(["a",{"id":"A"},{"name":"b"}])),
            ["a", "b"]
        );
    }
}
