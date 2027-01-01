use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const CONFIG_ROUTER: &[Route] = &[
    Route::new("GET", "/api/config", "get_config")
        .router("config_env")
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("include_defaults", Kind::Bool, false).fallback("true"),
        ]),
    Route::new("GET", "/api/config/issues", "get_config_issues")
        .router("config_env")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/config/defaults", "get_defaults").router("config_env"),
    Route::new("GET", "/api/config/schema", "get_schema")
        .router("config_env")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/egress/status", "get_egress_status")
        .router("config_env")
        .params(&[Param::new("profile", Kind::Str, false)]),
];
pub const ROUTER: &[Route] = &[
    Route::new("PUT", "/api/config", "update_config")
        .router("config_env")
        .body("ConfigUpdate", true)
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("preserve_language", Kind::Bool, false).fallback("false"),
        ]),
    Route::new("GET", "/api/env", "get_env_vars")
        .router("config_env")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/env", "set_env_var")
        .router("config_env")
        .body("EnvVarUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/providers/custom-endpoints",
        "list_custom_endpoints",
    )
    .router("config_env")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/providers/custom-endpoints",
        "upsert_custom_endpoint",
    )
    .router("config_env")
    .body("CustomEndpointUpdate", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/providers/custom-endpoints/{endpoint_id}/activate",
        "activate_custom_endpoint",
    )
    .router("config_env")
    .params(&[
        Param::new("endpoint_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "DELETE",
        "/api/providers/custom-endpoints/{endpoint_id}",
        "delete_custom_endpoint",
    )
    .router("config_env")
    .params(&[
        Param::new("endpoint_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/providers/custom-endpoints/validate",
        "validate_custom_endpoint",
    )
    .router("config_env")
    .body("CustomEndpointUpdate", true),
    Route::new(
        "POST",
        "/api/providers/validate",
        "validate_provider_credential",
    )
    .router("config_env")
    .body("EnvVarUpdate", true),
    Route::new("DELETE", "/api/env", "remove_env_var")
        .router("config_env")
        .body("EnvVarDelete", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/env/reveal", "reveal_env_var")
        .router("config_env")
        .body("EnvVarReveal", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::hermes_cli::config::readers! {
    ModelCfg {
        name => "",
        base_url => "",
    }
    Cfg {
        providers,
        custom_providers,
        agent,
    }
    AgentCfg {
        reasoning_overrides,
    }
}

pub fn lookup_transport_labels(key: &str) -> Option<&'static str> {
    match key {
        "chat_completions" => Some("Chat Completions"),
        "codex_responses" => Some("Responses API"),
        "anthropic_messages" => Some("Anthropic Messages"),
        _ => None,
    }
}

pub const ORDERED_SNAKE_ORIGIN_BOUND_FIELDS: &[&str] = &[
    "api_key",
    "key_env",
    "api_key_env",
    "key_cmd",
    "extra_headers",
];

pub fn matches_desktop_api_modes(value: &str) -> bool {
    matches!(
        value,
        "chat_completions" | "codex_responses" | "anthropic_messages"
    )
}

pub fn lookup_transport_routes(key: &str) -> Option<&'static str> {
    match key {
        "chat_completions" => Some("/chat/completions"),
        "codex_responses" => Some("/responses"),
        "anthropic_messages" => Some("/messages"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Payload {
        data,
    }
}

pub const REVEAL_MAX_PER_WINDOW: usize = 5;
pub const REVEAL_WINDOW_SECONDS: usize = 30;

crate::native::inputs::fields! {
    @module runtime_inputs;
    CatMeta {
        advanced => false,
        category => "",
        description => "",
        provider => "",
        provider_label => "",
        provider_primary => false,
        provider_profiles => [],
        url,
    }
    Existing {
        advanced => true,
        auxiliary,
        delegation,
        description,
        model,
        name,
        provider,
        url,
    }
    Profile {
        provider,
    }
    Raw {
        providers,
    }
    RawEntry {
        api || "",
        base_url,
        default_model,
        discover_models => true,
        model,
        name,
        url,
    }
}

crate::native::inputs::required! {
    Cfg {
        model,
    }
    Entry {
        base_url,
        key_env,
        models,
        name,
    }
    Raw {
        providers,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        api_mode_or_transport ["api_mode", "transport"],
        base_url_or_api ["base_url", "api"],
        model_or_default_model ["model", "default_model"],
    }
    RawEntry {
        base_url_or_url_or_api ["base_url", "url", "api"],
        model_or_default_model ["model", "default_model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        reasoning_overrides,
    }
    Cfg {
        agent,
        custom_providers,
        providers,
    }
    Deleg {
        base_url,
        provider || "",
    }
    Entry {
        api || "",
        api_mode,
        base_url,
        default_model,
        discover_models => true,
        model,
        models,
        provider,
        provider_key,
        transport || "",
    }
    Merged {
        auxiliary,
        model,
    }
    ModelCfg {
        base_url => "",
        name => "",
    }
    Result {
        found,
    }
}

crate::native::inputs::edits! {
    Entry {
        pop_api_mode remove ["api_mode"] => null,
        pop_key_env remove ["key_env"] => null,
        pop_transport remove ["transport"] => null,
    }
    Level {
        pop_context_length remove ["context_length"] => null,
    }
    ModelCfg {
        pop_context_length remove ["context_length"] => null,
    }
}

crate::native::inputs::assign! {
    AgentCfg {
        set_reasoning_overrides ["reasoning_overrides"],
    }
    Cfg {
        set_agent ["agent"],
        set_model ["model"],
        set_providers ["providers"],
    }
    Entry {
        set_api_mode ["api_mode"],
        set_key_env ["key_env"],
        set_model ["model"],
        set_models ["models"],
        set_provider_primary ["provider_primary"],
    }
    Level {
        set_context_length ["context_length"],
    }
    ModelCfg {
        set_context_length ["context_length"],
        set_key_env ["key_env"],
    }
    Response {
        set_id ["id"],
        set_ok ["ok"] => true,
    }
    Row {
        set_category ["category"] => "custom",
    }
}

crate::native::inputs::checks! {
    Entry {
        has_key_env ["key_env"] truthy,
        has_provider_key ["provider_key"] truthy,
    }
    Result {
        has_found ["found"] truthy,
    }
}

crate::native::inputs::normalized! {
    Deleg {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Entry {
        api_strip ["api"] trim false true => "",
        key_env_strip ["key_env"] trim true true => "",
        name_lower ["name"] lower false false,
    }
    ModelCfg {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    RawEntry {
        api_strip ["api"] trim false true => "",
    }
}

use super::_common::{credential_preview, is_preview, section, settings_owner};
use crate::{
    amateras_constants::parse_reasoning_effort,
    hermes_cli::{
        config_providers::{canonical_api_mode, find_provider_entry},
        config_secret_refs::{env_still_referenced, is_env_reference, provider_name_key_env},
        model_assignment::validated_main_model_selection,
        runtime_provider_backends::validate_endpoint,
        web_deps::{Host, Invocation},
        web_server_sessions::Response as Reply,
    },
    utils::urls::same_base_url_origin,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn endpoint_id(raw: &str) -> String {
    let mut id = String::new();
    let mut separator = false;
    for c in raw.trim().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
            if separator {
                id.push('-');
                separator = false
            }
            id.push(c.to_ascii_lowercase())
        } else {
            separator = true
        }
    }
    let id = id.trim_matches(['-', '_']);
    if id.is_empty() {
        "custom".into()
    } else {
        id.into()
    }
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}
fn first<'a>(v: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .map(|k| field(v, k))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}
const ADDRESSES: &[&str] = &["base_url", "baseUrl", "url", "api"];
const AUTH: &[&str] = &[
    "api_key",
    "apiKey",
    "key_env",
    "keyEnv",
    "api_key_env",
    "apiKeyEnv",
    "key_cmd",
    "keyCmd",
    "extra_headers",
    "extraHeaders",
];
fn remove(v: &mut Value, fields: &[&str]) {
    if let Some(m) = v.as_object_mut() {
        for key in fields {
            m.remove(*key);
        }
    }
}
pub fn endpoint_models(v: &Value) -> Vec<String> {
    let mut list = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |s: &str| {
        let name = s.trim();
        if !name.is_empty() && seen.insert(name.to_string()) {
            list.push(name.to_string())
        }
    };
    push(first(v, &["model", "default_model", "defaultModel"]));
    if let Some(m) = v["models"].as_object() {
        for k in m.keys() {
            push(k)
        }
    }
    if let Some(a) = v["models"].as_array() {
        for item in a.iter().filter_map(Value::as_str) {
            push(item)
        }
    }
    list
}
fn current(cfg: &Value, id: &str, v: &Value) -> bool {
    let model = &cfg["model"];
    let provider = field(model, "provider").to_ascii_lowercase();
    let key = provider.strip_prefix("custom:").unwrap_or(&provider);
    !key.is_empty() && (key.eq_ignore_ascii_case(id) || key.eq_ignore_ascii_case(field(v, "name")))
}
fn mode(entry: &Value) -> String {
    let value = canonical_api_mode(first(entry, &["api_mode", "apiMode", "transport"]))
        .to_ascii_lowercase();
    if matches_desktop_api_modes(&value) {
        value
    } else {
        String::new()
    }
}
fn context(v: &Value, model: &str) -> Option<u64> {
    [
        &v["models"][model]["context_length"],
        &v["context_length"],
        &v["contextLength"],
    ]
    .into_iter()
    .filter_map(Value::as_u64)
    .find(|n| *n > 0)
}
fn safe_url(url: &str) -> &str {
    if url.contains(['@', '?', '#']) || url.chars().any(char::is_control) {
        ""
    } else {
        url
    }
}
#[derive(Default, Clone)]
pub struct EndpointState {
    pub config: Value,
    /// Only credentials belonging to this profile's custom endpoints.
    pub keys: BTreeMap<String, String>,
    pub pooled: BTreeSet<String>,
}
pub struct EndpointEdit {
    pub config: Value,
    pub key: Option<(String, Option<String>)>,
    pub response: Value,
}
pub trait EndpointStore {
    fn read(&self) -> Result<EndpointState, u16>;
    fn managed(&self) -> bool {
        false
    }
    /// Recheck revision, administrator locks and environment ownership under one write lock.
    fn commit(&self, previous: &EndpointState, edit: &EndpointEdit) -> Result<(), u16>;
}
fn env_name(id: &str, v: &Value) -> String {
    let key = first(v, &["key_env", "keyEnv"]);
    if key.starts_with("AMATERAS_CUSTOM_") || key.starts_with("AMATERAS_PROVIDER_") {
        key.into()
    } else {
        provider_name_key_env(id)
    }
}
fn active_legacy(cfg: &Value, v: &Value) -> bool {
    let m = &cfg["model"];
    field(m, "provider").eq_ignore_ascii_case("custom")
        && !field(m, "base_url").is_empty()
        && field(m, "base_url").trim_end_matches('/') == first(v, ADDRESSES).trim_end_matches('/')
}
impl EndpointState {
    fn row(&self, id: &str, v: &Value, source: &str, active: bool) -> Value {
        let mut models = endpoint_models(v);
        if source == "direct-config" {
            let name = first(v, &["default", "name"]);
            if !name.is_empty() {
                models = vec![name.into()]
            }
        }
        let model = models.first().map(String::as_str).unwrap_or_default();
        let raw = first(v, &["api_key", "apiKey"]);
        let reference = if is_env_reference(raw) {
            &raw[2..raw.len() - 1]
        } else {
            first(v, &["key_env", "keyEnv", "api_key_env", "apiKeyEnv"])
        };
        let key = if !raw.is_empty() && !is_env_reference(raw) {
            raw
        } else {
            self.keys
                .get(reference)
                .map(String::as_str)
                .unwrap_or_default()
        };
        let name = if source == "direct-config" {
            "Custom"
        } else {
            v["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(id)
        };
        let pin = self.config["model"]["context_length"].as_u64().filter(|n| {
            *n > 0 && active && first(&self.config["model"], &["default", "name"]) == model
        });
        json!({"id":id,"name":name,"base_url":safe_url(first(v,ADDRESSES)),"model":model,"models":models,
 "api_mode":mode(v),"context_length":pin.or_else(||context(v,model)),"discover_models":v["discover_models"].as_bool().unwrap_or(true),
 "has_api_key":!key.is_empty(),"api_key_preview":credential_preview(key),"is_current":active,"source":source})
    }
    pub fn list(&self) -> Value {
        let cfg = &self.config;
        let mut rows = Vec::new();
        let mut seen = BTreeSet::new();
        if let Some(map) = cfg["providers"].as_object() {
            for (id, v) in map {
                if first(v, ADDRESSES).is_empty() {
                    continue;
                }
                seen.insert(id.clone());
                rows.push(self.row(id, v, "providers", current(cfg, id, v)));
            }
        }
        for v in cfg["custom_providers"].as_array().into_iter().flatten() {
            let id = endpoint_id(field(v, "name"));
            if !field(v, "name").is_empty()
                && !first(v, ADDRESSES).is_empty()
                && seen.insert(id.clone())
            {
                rows.push(self.row(&id, v, "custom_providers", active_legacy(cfg, v)))
            }
        }
        let m = &cfg["model"];
        if active_legacy(cfg, m)
            && !seen.contains("custom")
            && !rows.iter().any(|r| r["is_current"] == true)
        {
            rows.insert(0, self.row("custom", m, "direct-config", true))
        }
        json!({"endpoints":rows,"current":{"provider":field(m,"provider"),"model":first(m,&["default","name"]),"base_url":safe_url(field(m,"base_url"))}})
    }
}
fn take_entry(cfg: &mut Value, raw: &str) -> Result<(String, Value, bool), u16> {
    let slug = endpoint_id(raw);
    if !cfg["providers"].is_null() && !cfg["providers"].is_object() {
        return Err(409);
    }
    let providers = section(cfg, "providers");
    let found = find_provider_entry(providers, raw)
        .or_else(|| find_provider_entry(providers, &slug))
        .map(|(k, _)| k.to_owned());
    if let Some(id) = found {
        let entry = providers.as_object_mut().unwrap().remove(&id).unwrap();
        if first(&entry, ADDRESSES).is_empty() {
            return Err(409);
        }
        return Ok((id, entry, false));
    }
    if providers.get(&slug).is_some() {
        return Err(409);
    }
    if let Some(list) = cfg["custom_providers"].as_array_mut() {
        if let Some(i) = list
            .iter()
            .position(|v| !field(v, "name").is_empty() && endpoint_id(field(v, "name")) == slug)
        {
            return Ok((slug, list.remove(i), true));
        }
    }
    Ok((slug, json!({}), false))
}
fn set_context(v: &mut Value, length: Option<u64>) {
    remove(v, &["context_length", "contextLength"]);
    if let Some(n) = length.filter(|n| *n > 0) {
        v["context_length"] = n.into()
    }
}
fn catalog(cfg: &mut Value, v: &mut Value, body: &Value) -> Result<(), u16> {
    let mut model = field(body, "model");
    let mut models = if v["models"].is_object() {
        v["models"].clone()
    } else {
        json!({})
    };
    for id in endpoint_models(v)
        .iter()
        .map(String::as_str)
        .chain(
            body["models"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .chain([model])
    {
        if !id.trim().is_empty() {
            section(&mut models, id.trim());
        }
    }
    for detail in body["model_details"].as_array().into_iter().flatten() {
        let id = field(detail, "id");
        if id.is_empty() {
            continue;
        }
        let row = section(&mut models, id);
        for k in ["canonical_model", "reasoning_effort"] {
            let value = field(detail, k);
            if !value.is_empty() {
                row[k] = value.into()
            }
        }
        let canonical = field(detail, "canonical_model");
        if id == field(body, "model") && !canonical.is_empty() && canonical != id {
            model = canonical;
            let effort = field(detail, "reasoning_effort").to_ascii_lowercase();
            if parse_reasoning_effort(&json!(effort)).is_some() {
                if !cfg["agent"].is_null() && !cfg["agent"].is_object() {
                    return Err(409);
                }
                let agent = section(cfg, "agent");
                if !agent["reasoning_overrides"].is_null()
                    && !agent["reasoning_overrides"].is_object()
                {
                    return Err(409);
                }
                section(agent, "reasoning_overrides")[model] = effort.into();
            }
        }
    }
    let row = section(&mut models, model);
    if let Some(length) = body.get("context_length") {
        set_context(row, length.as_u64());
        set_context(v, length.as_u64())
    }
    v["models"] = models;
    v["model"] = model.into();
    Ok(())
}

fn assign(cfg: &mut Value, id: &str, v: &Value) -> Reply {
    let url = first(v, ADDRESSES);
    validate_endpoint("custom", url).map_err(|_| 400u16)?;
    let models = endpoint_models(v);
    let model = models.first().ok_or(400u16)?;
    validated_main_model_selection("custom", model, Some(url), &models, false)
        .map_err(|_| 400u16)?;
    if !cfg["model"].is_null() && !cfg["model"].is_object() && !cfg["model"].is_string() {
        return Err(409);
    }
    let m = section(cfg, "model");
    remove(m, AUTH);
    remove(m, ADDRESSES);
    remove(
        m,
        &[
            "name",
            "api_mode",
            "apiMode",
            "transport",
            "context_length",
            "contextLength",
        ],
    );
    m["provider"] = id.into();
    m["default"] = model.clone().into();
    m["base_url"] = url.into();
    let key = first(v, &["key_env", "keyEnv", "api_key_env", "apiKeyEnv"]);
    if !key.is_empty() {
        m["key_env"] = key.into()
    } else if !first(v, &["api_key", "apiKey"]).is_empty() {
        m["api_key"] = first(v, &["api_key", "apiKey"]).into()
    }
    let api = mode(v);
    if !api.is_empty() {
        m["api_mode"] = api.into()
    }
    set_context(m, context(v, model));
    Ok(json!({"ok":true,"provider":id,"model":model}))
}

impl EndpointState {
    pub fn change(&self, op: &str, raw: &str, body: &Value) -> Result<EndpointEdit, u16> {
        if !self.config.is_object() {
            return Err(503);
        }
        let mut next = self.clone();
        let cfg = &mut next.config;
        let create = op == "upsert_custom_endpoint";
        let requested = if create {
            first(body, &["id", "name"])
        } else {
            raw
        };
        if requested.trim().is_empty() {
            return Err(400);
        }
        let (id, mut entry, legacy) = take_entry(cfg, requested)?;
        let existing = !first(&entry, ADDRESSES).is_empty();
        if !existing && id != "custom" && crate::providers::ADOPTED_PROVIDERS.contains(&id.as_str())
        {
            return Err(409);
        }
        if !existing && !create {
            return Err(404);
        }
        let active = existing
            && if legacy {
                active_legacy(cfg, &entry)
            } else {
                current(cfg, &id, &entry)
            };
        let key_name = env_name(&id, &entry);
        let mut key = None;
        match op {
            "delete_custom_endpoint" => {
                if active {
                    let m = &mut cfg["model"];
                    remove(m, AUTH);
                    remove(m, ADDRESSES);
                    remove(m, &["provider"]);
                }
                if !env_still_referenced(
                    cfg,
                    &key_name,
                    self.keys.get(&key_name).map(String::as_str),
                ) && next.keys.remove(&key_name).is_some()
                {
                    key = Some((key_name, None))
                }
            }
            "activate_custom_endpoint" => {
                let response = assign(cfg, &id, &entry)?;
                cfg["providers"][&id] = entry;
                return Ok(EndpointEdit {
                    config: next.config,
                    key,
                    response,
                });
            }
            "upsert_custom_endpoint" => {
                let name = field(body, "name");
                let url = field(body, "base_url").trim_end_matches('/');
                if name.is_empty() || field(body, "model").is_empty() {
                    return Err(400);
                }
                validate_endpoint("custom", url).map_err(|_| 400u16)?;
                let moved = ADDRESSES
                    .iter()
                    .map(|k| field(&entry, k))
                    .any(|s| !s.is_empty() && !same_base_url_origin(s, url));
                let submitted = body["api_key"].as_str().map(str::trim);
                let protected =
                    AUTH.iter().any(|k| !entry[*k].is_null()) || self.pooled.contains(&id);
                if moved && protected && submitted.is_none() {
                    return Err(400);
                }
                if moved {
                    remove(&mut entry, AUTH)
                }
                remove(&mut entry, ADDRESSES);
                entry["name"] = name.into();
                entry["base_url"] = url.into();
                entry["discover_models"] = body["discover_models"].as_bool().unwrap_or(true).into();
                if let Some(value) = body["api_mode"].as_str() {
                    remove(&mut entry, &["api_mode", "apiMode", "transport"]);
                    if !value.is_empty() {
                        if !matches_desktop_api_modes(value) {
                            return Err(400);
                        }
                        entry["api_mode"] = value.into()
                    }
                }
                catalog(cfg, &mut entry, body)?;
                let inline = first(&entry, &["api_key", "apiKey"]).to_owned();
                let update = submitted.or_else(|| {
                    (!inline.is_empty() && !is_env_reference(&inline)).then_some(inline.as_str())
                });
                if active && (moved || update.is_some()) {
                    remove(&mut cfg["model"], AUTH);
                }
                if let Some(value) = update {
                    remove(
                        &mut entry,
                        &[
                            "api_key",
                            "apiKey",
                            "key_env",
                            "keyEnv",
                            "api_key_env",
                            "apiKeyEnv",
                            "key_cmd",
                            "keyCmd",
                        ],
                    );
                    let shared = env_still_referenced(
                        cfg,
                        &key_name,
                        self.keys.get(&key_name).map(String::as_str),
                    );
                    if value.is_empty() {
                        if !shared && next.keys.remove(&key_name).is_some() {
                            key = Some((key_name, None))
                        }
                    } else {
                        if is_preview(value)
                            || is_env_reference(value)
                            || value.chars().any(char::is_control)
                        {
                            return Err(400);
                        }
                        if shared && self.keys.get(&key_name).is_none_or(|s| s != value) {
                            return Err(409);
                        }
                        if !shared {
                            next.keys.insert(key_name.clone(), value.into());
                            key = Some((key_name.clone(), Some(value.into())));
                        }
                        entry["key_env"] = key_name.into()
                    }
                }
                if body["make_default"] == true {
                    assign(cfg, &id, &entry)?;
                } else if active {
                    let m = &mut cfg["model"];
                    if moved || update.is_some() {
                        remove(m, ADDRESSES);
                        m["base_url"] = url.into();
                        if let Some(k) = entry["key_env"].as_str() {
                            m["key_env"] = k.into()
                        }
                    }
                    if body.get("context_length").is_some()
                        && first(m, &["default", "name"]) == field(&entry, "model")
                    {
                        set_context(m, body["context_length"].as_u64())
                    }
                }
                cfg["providers"][&id] = entry;
            }
            _ => return Err(403),
        }
        let mut response = next.list();
        response["ok"] = true.into();
        if create {
            response["id"] = id.into()
        }
        Ok(EndpointEdit {
            config: next.config,
            key,
            response,
        })
    }
}
pub struct CustomEndpoints<'a> {
    pub profiles: BTreeMap<String, &'a dyn EndpointStore>,
    pub default_profile: &'a str,
    pub writable: bool,
}
impl Host for CustomEndpoints<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && match (call.request.route.method, call.request.route.operation) {
                ("GET", "list_custom_endpoints") => true,
                ("POST", "activate_custom_endpoint" | "upsert_custom_endpoint")
                | ("DELETE", "delete_custom_endpoint") => self.writable,
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let store = self
            .profiles
            .get(settings_owner(&call, self.default_profile)?)
            .ok_or(404u16)?;
        let op = call.request.route.operation;
        if op == "list_custom_endpoints" {
            return Ok(store.read()?.list());
        }
        if store.managed() {
            return Err(409);
        }
        let before = store.read()?;
        let edit = before.change(
            op,
            field(&args, "endpoint_id"),
            call.json.unwrap_or(&Value::Null),
        )?;
        store.commit(&before, &edit)?;
        Ok(edit.response)
    }
}

use super::_common::ProfileSettings;
use crate::hermes_cli::{
    config_defaults::default_config,
    config_value_checks::validate_config_structure,
    web_server_config::{config_for_web, merge_web_config, schema_for_profile, ConfigPolicy},
};
pub struct Configuration<'a> {
    pub settings: &'a dyn ProfileSettings,
    pub policy: &'a dyn ConfigPolicy,
}
pub struct Configurations<'a> {
    pub profiles: BTreeMap<String, Configuration<'a>>,
    pub default_profile: &'a str,
    pub writable: bool,
}
fn approval_mode(cfg: &Value, defaults: &Value) -> &'static str {
    crate::approval::context::normalize_approval_mode(
        cfg["approvals"]
            .get("mode")
            .unwrap_or(&defaults["approvals"]["mode"]),
    )
}
impl Host for Configurations<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && match (call.request.route.method, call.request.route.operation) {
                (
                    "GET",
                    "get_config" | "get_config_issues" | "get_defaults" | "get_schema"
                    | "get_egress_status",
                ) => true,
                ("PUT", "update_config") => self.writable,
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let owner = settings_owner(&call, self.default_profile)?;
        let profile = self.profiles.get(owner).ok_or(404u16)?;
        let policy = profile.policy;
        let store = profile.settings;
        let args = call.arguments()?;
        let defaults = default_config();
        match call.request.route.operation {
            "get_defaults" => Ok(defaults),
            "get_schema" => Ok(schema_for_profile(policy)),
            "get_egress_status" => Ok(json!({"text":policy.egress_status()?})),
            "get_config" => config_for_web(
                &store.load()?,
                (args["include_defaults"] != false).then_some(&defaults),
            ),
            "get_config_issues" => {
                let raw = store.load()?;
                let issues=validate_config_structure(&raw,&defaults).into_iter().map(|issue|json!({"severity":issue.severity,"message":issue.message,"hint":issue.hint})).collect::<Vec<_>>();
                Ok(json!({"issues":issues}))
            }
            "update_config" => {
                if store.managed() {
                    return Err(409);
                }
                let before = store.load()?;
                let next = merge_web_config(
                    &before,
                    &defaults,
                    call.json.ok_or(422u16)?,
                    policy,
                    args["preserve_language"] == true,
                )?;
                if next != before {
                    store.replace(&before, &next)?;
                    if owner == self.default_profile
                        && approval_mode(&before, &defaults) != approval_mode(&next, &defaults)
                    {
                        policy.approvals_changed()
                    }
                }
                Ok(json!({"ok":true}))
            }
            _ => Err(403),
        }
    }
}
use crate::hermes_cli::credential_lifecycle::{permitted_name, Change, Credentials};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct EnvironmentCatalog {
    pub declared: serde_json::Map<String, Value>,
    pub providers: Vec<Value>,
    pub channels: BTreeSet<String>,
}
impl EnvironmentCatalog {
    pub fn builtin(providers: Vec<Value>, channels: BTreeSet<String>) -> Result<Self, u16> {
        Ok(Self {
            declared: crate::hermes_cli::config_defaults::optional_env_vars()
                .copy()
                .map_err(|_| 503u16)?,
            providers,
            channels,
        })
    }
    fn provider_fields(&self) -> BTreeMap<String, Value> {
        let mut fields: BTreeMap<String, Value> = BTreeMap::new();
        for d in &self.providers {
            let slug = field(d, "slug");
            if field(d, "tab") != "keys" || slug.is_empty() {
                continue;
            }
            let label = field(d, "label");
            let card = |description: &str, password: bool, advanced: bool| json!({"provider":slug,"provider_label":label,"category":"provider","description":description,"is_password":password,"advanced":advanced,"url":null});
            for (index, k) in d["api_key_env_vars"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let Some(key) = k.as_str().filter(|s| permitted_name(s)) else {
                    continue;
                };
                if self
                    .declared
                    .get(key)
                    .is_some_and(|v| !matches!(field(v, "category"), "" | "provider"))
                {
                    continue;
                }
                let mut info = card(field(d, "description"), true, false);
                info["url"] = d["signup_url"].clone();
                info["provider_primary"] = json!(index == 0);
                let profile = |v: &Value| json!({"provider":v["provider"],"provider_label":v["provider_label"],"description":v["description"],"url":v["url"],"primary":v["provider_primary"]==true});
                if let Some(old) = fields.get_mut(key) {
                    if old["provider"] == slug {
                        continue;
                    }
                    if !old["provider_profiles"].is_array() {
                        old["provider_profiles"] = json!([profile(old)])
                    }
                    let profiles = old["provider_profiles"].as_array_mut().unwrap();
                    if profiles.iter().all(|p| p["provider"] != slug) {
                        profiles.push(profile(&info))
                    }
                } else {
                    fields.insert(key.into(), info);
                }
            }
            let base = field(d, "base_url_env_var");
            if permitted_name(base) {
                fields
                    .entry(base.into())
                    .or_insert_with(|| card(&format!("{label} base URL override"), false, true));
            }
            let names: &[&str] = match field(d, "auth_type") {
                "aws_sdk" => &["AWS_REGION", "AWS_PROFILE"],
                "vertex" => &["VERTEX_CREDENTIALS_PATH"],
                _ => &[],
            };
            for name in names {
                fields
                    .entry((*name).into())
                    .or_insert_with(|| card(&format!("{label} ({name})"), false, true));
            }
        }
        fields
    }
    pub fn owners(&self, key: &str) -> Vec<String> {
        self.providers
            .iter()
            .filter(|d| {
                d["api_key_env_vars"]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|n| n == key))
            })
            .map(|d| field(d, "slug").to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    }
    pub fn list(&self, state: &Credentials) -> Value {
        let catalog = self.provider_fields();
        let mut rows = json!({});
        for name in self
            .declared
            .keys()
            .chain(catalog.keys())
            .chain(state.variables.keys())
        {
            if rows.get(name).is_some() || !permitted_name(name) {
                continue;
            }
            let custom = !self.declared.contains_key(name) && !catalog.contains_key(name);
            let managed = self.channels.contains(name);
            if custom && managed {
                continue;
            }
            let info = self.declared.get(name).unwrap_or(&Value::Null);
            let cat = catalog.get(name).unwrap_or(&Value::Null);
            let fallback = |k: &str| {
                let v = field(info, k);
                if v.is_empty() {
                    field(cat, k)
                } else {
                    v
                }
            };
            let value = state.variables.get(name).map(String::as_str).unwrap_or("");
            rows[name] = json!({"is_set":!value.is_empty(),"redacted_value":credential_preview(value),
 "category":if custom{"custom"}else{fallback("category")},"description":fallback("description"),
 "url":info.get("url").filter(|u|!u.is_null()).unwrap_or(&cat["url"]),
 "is_password":custom||info["password"].as_bool().unwrap_or(cat["is_password"]==true),
 "tools":info["tools"].as_array().cloned().unwrap_or_default(),
 "advanced":info["advanced"].as_bool().unwrap_or(cat["advanced"]==true),
 "channel_managed":managed,"provider":field(cat,"provider"),"provider_label":field(cat,"provider_label"),
 "provider_profiles":cat["provider_profiles"].as_array().cloned().unwrap_or_default(),
 "provider_primary":cat["provider_primary"]==true,"custom":custom});
        }
        rows
    }
}

#[derive(Default)]
pub struct RevealWindow(Mutex<VecDeque<Instant>>);
impl RevealWindow {
    pub fn admit(&self, now: Instant) -> Result<(), u16> {
        let mut q = self.0.lock().map_err(|_| 503u16)?;
        while q
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= Duration::from_secs(30))
        {
            q.pop_front();
        }
        if q.len() >= 5 {
            return Err(429);
        }
        q.push_back(now);
        Ok(())
    }
}

pub trait EnvironmentStore {
    fn read(&self) -> Result<Credentials, u16>;
    fn writable(&self, key: &str) -> bool;
    /// Commit the settings, keys, pool and suppression changes together.
    /// Refresh the listed providers from local sources on successful updates.
    fn commit(&self, previous: &Credentials, change: &Change, setup: bool) -> Result<(), u16>;
    /// Record only the variable name. By default disclosure is unavailable.
    fn audit_reveal(&self, _key: &str) -> Result<(), u16> {
        Err(403)
    }
}
pub struct EnvironmentProfile<'a> {
    pub store: &'a dyn EnvironmentStore,
    pub catalog: &'a EnvironmentCatalog,
}
pub struct Environments<'a> {
    pub profiles: BTreeMap<String, EnvironmentProfile<'a>>,
    pub default_profile: &'a str,
    pub writable: bool,
    pub reveals: Option<&'a RevealWindow>,
}
impl Host for Environments<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && match (call.request.route.method, call.request.route.operation) {
                ("GET", "get_env_vars") => call.principal.is_some_and(|p| p.local_owner),
                ("PUT", "set_env_var") | ("DELETE", "remove_env_var") => {
                    self.writable && call.principal.is_some_and(|p| p.local_owner)
                }
                ("POST", "reveal_env_var") => {
                    self.reveals.is_some()
                        && call.principal.is_some_and(|p| {
                            p.local_owner
                                && matches!(
                                    p.source,
                                    crate::hermes_cli::dashboard_auth::base::Source::Session
                                )
                        })
                }
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let p = self
            .profiles
            .get(settings_owner(&call, self.default_profile)?)
            .ok_or(404u16)?;
        let op = call.request.route.operation;
        if op == "get_env_vars" {
            return Ok(p.catalog.list(&p.store.read()?));
        }
        let body = call.json.ok_or(422u16)?;
        let key = body["key"].as_str().ok_or(422u16)?;
        if !permitted_name(key) {
            return Err(400);
        }
        if op == "reveal_env_var" {
            self.reveals.ok_or(403u16)?.admit(Instant::now())?;
            let state = p.store.read()?;
            let v = state.variables.get(key).ok_or(404u16)?;
            p.store.audit_reveal(key)?;
            return Ok(json!({"key":key,"value":v}));
        }
        if !p.store.writable(key) {
            return Err(409);
        }
        let value = if op == "set_env_var" {
            Some(body["value"].as_str().ok_or(422u16)?)
        } else {
            None
        };
        let before = p.store.read()?;
        let change = before.prepare(key, value, &p.catalog.owners(key))?;
        p.store.commit(
            &before,
            &change,
            value.is_some() && body["provider_setup"] == true,
        )?;
        Ok(change.response)
    }
}
