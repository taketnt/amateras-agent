//! Declarative provider metadata. No environment reads, credential discovery
//! or transport creation takes place while validating a profile.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

pub fn check_default_timeouts(settings: &Value) -> Result<(), String> {
    for field in ["request_timeout_seconds", "stale_timeout_seconds"] {
        let v = &settings[field];
        if !v.is_null() && !v.as_f64().is_some_and(|n| n.is_finite() && n > 0.0) {
            return Err(format!(
                "{field} must be a finite, positive number of seconds"
            ));
        }
    }
    Ok(())
}
fn valid_header(key: &str, value: &str) -> bool {
    !key.is_empty()
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !value.chars().any(char::is_control)
        && !matches!(
            key.to_ascii_lowercase().as_str(),
            "authorization"
                | "proxy-authorization"
                | "cookie"
                | "set-cookie"
                | "x-api-key"
                | "api-key"
                | "host"
                | "content-length"
                | "transfer-encoding"
        )
}
pub struct LazyHeaders<F> {
    build: F,
    resolved: OnceLock<Result<BTreeMap<String, String>, String>>,
}
impl<F: Fn() -> BTreeMap<String, String>> LazyHeaders<F> {
    pub fn new(build: F) -> Self {
        Self {
            build,
            resolved: OnceLock::new(),
        }
    }
    pub fn resolved(&self) -> Result<&BTreeMap<String, String>, &str> {
        self.resolved
            .get_or_init(|| {
                let headers = (self.build)();
                if headers.iter().all(|(k, v)| valid_header(k, v)) {
                    Ok(headers)
                } else {
                    Err("invalid default headers".into())
                }
            })
            .as_ref()
            .map_err(String::as_str)
    }
}
pub(crate) fn hostname(url: &str) -> Option<String> {
    let url = url.trim();
    if crate::utils::url_safety::http_url_syntax_error(url).is_some() {
        return None;
    }
    let authority = url.split_once("://")?.1.split(['/', '?', '#']).next()?;
    if authority.contains('@') {
        return None;
    }
    let host = if let Some(tail) = authority.strip_prefix('[') {
        tail.split_once(']')?.0
    } else {
        authority.split(':').next()?
    };
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    (!name.is_empty()).then_some(name)
}
pub(crate) fn contains_secrets(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, v)| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "api_key"
                    | "api-key"
                    | "authorization"
                    | "proxy-authorization"
                    | "cookie"
                    | "access_token"
                    | "refresh_token"
                    | "client_secret"
                    | "password"
                    | "private_key"
                    | "x-api-key"
            ) || contains_secrets(v)
        }),
        Value::Array(a) => a.iter().any(contains_secrets),
        _ => false,
    }
}
#[derive(Clone, PartialEq)]
pub struct ProviderProfile(Value);
impl std::fmt::Debug for ProviderProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderProfile")
            .field("name", &self.name())
            .finish_non_exhaustive()
    }
}
impl ProviderProfile {
    pub fn from_mapping(value: &Value) -> Result<Self, String> {
        let input = value.as_object().ok_or("expected provider object")?;
        let name = value["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing provider name")?;
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("invalid provider name".into());
        }
        check_default_timeouts(value)?;
        if contains_secrets(value) {
            return Err("credentials cannot be embedded in provider metadata".into());
        }
        let mut p = json!({"api_mode":"chat_completions","auth_type":"api_key","display_name":"","description":"",
            "signup_url":"","base_url":"","models_url":"","hostname":"","default_aux_model":"","models_dev_id":"",
            "aliases":[],"env_vars":[],"secret_env_vars":[],"fallback_models":[],"hostnames":[],"metadata_hostnames":[],
            "static_models":[],"unsupported_response_formats":[],"model_aliases":{},"default_headers":{},"model_capabilities":{}});
        let features = json!({"supports_streaming":null,"supports_health_check":true,"supports_model_listing":true,"supports_vision":false,
            "supports_vision_tool_messages":true,"supports_prompt_cache_key":false,"hidden":false,"aggregator":false,
            "responses_replay_item_ids":true,"responses_prompt_cache_key":true,"responses_trusts_completed_status":true,
            "responses_native_compaction":true,"responses_profile_reasoning":false,"forwards_max_tokens":false,
            "replays_tool_call_signatures":false,"strict_client":false,"catalog_aliases":false});
        if let (Some(defaults), Value::Object(flags)) = (p.as_object_mut(), features) {
            defaults.extend(flags)
        }
        for (key, v) in input {
            if let Some(default) = p.get(key) {
                if (default.is_boolean() && !v.is_boolean())
                    || (default.is_string() && !v.is_string())
                    || (default.is_object() && !v.is_object())
                    || (default.is_array() && !v.is_array())
                {
                    return Err(format!("invalid provider field {key}"));
                }
            }
            p[key] = v.clone()
        }
        if !p["supports_streaming"].is_null() && !p["supports_streaming"].is_boolean() {
            return Err("invalid streaming flag".into());
        }
        for key in [
            "aliases",
            "env_vars",
            "secret_env_vars",
            "fallback_models",
            "hostnames",
            "metadata_hostnames",
            "unsupported_response_formats",
        ] {
            for v in p[key].as_array().ok_or("expected list")? {
                if !v
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
                {
                    return Err(format!("invalid {key} entry"));
                }
            }
        }
        for key in ["env_vars", "secret_env_vars"] {
            if p[key].as_array().into_iter().flatten().any(|v| {
                v.as_str()
                    .is_none_or(|s| !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            }) {
                return Err("expected environment variable names".into());
            }
        }
        for (k, v) in p["default_headers"].as_object().ok_or("invalid headers")? {
            if !v.as_str().is_some_and(|s| valid_header(k, s)) {
                return Err("invalid default headers".into());
            }
        }
        Ok(Self(p))
    }
    pub fn as_mapping(&self) -> &Value {
        &self.0
    }
    pub fn name(&self) -> &str {
        self.0["name"].as_str().unwrap_or_default()
    }
    pub fn strings(&self, key: &str) -> impl Iterator<Item = &str> {
        self.0
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    }
    pub fn aliases(&self) -> impl Iterator<Item = &str> {
        self.strings("aliases")
    }
    pub fn listed(&self, configured: bool) -> bool {
        self.0["hidden"] != true || configured
    }
    pub fn get_hostname(&self) -> String {
        self.0["hostname"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| hostname(self.0["base_url"].as_str()?))
            .unwrap_or_default()
    }
    pub fn normalize_model_id<'a>(&'a self, model: &'a str) -> &'a str {
        self.0["model_aliases"][model].as_str().unwrap_or(model)
    }
    pub fn get_max_tokens(&self, model: &str) -> Option<u64> {
        self.0["model_capabilities"][self.normalize_model_id(model)]["max_tokens"]
            .as_u64()
            .or_else(|| self.0["default_max_tokens"].as_u64())
            .filter(|&n| n > 0)
    }
    pub fn get_model_context_length(&self, model: &str) -> Option<u64> {
        self.0["model_capabilities"][self.normalize_model_id(model)]["context_length"]
            .as_u64()
            .filter(|&n| n > 0)
    }
    /// Returns only an endpoint descriptor, never an authenticated request.
    pub fn models_endpoint(&self, base: Option<&str>) -> Option<String> {
        if self.0["supports_model_listing"] != true {
            return None;
        }
        let configured = self.0["base_url"].as_str()?.trim_end_matches('/');
        let base = base
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(configured)
            .trim_end_matches('/');
        let explicit = self.0["models_url"].as_str()?.trim();
        let url = if base == configured && !explicit.is_empty() {
            explicit.to_owned()
        } else {
            format!("{base}/models")
        };
        if url.contains(['?', '#']) {
            return None;
        }
        hostname(&url)?;
        Some(url)
    }
}
pub fn catalog_ids(response: &Value) -> Option<Vec<String>> {
    let items = response
        .as_array()
        .or_else(|| response["data"].as_array())?;
    let mut seen = BTreeSet::new();
    Some(
        items
            .iter()
            .filter_map(|v| v["id"].as_str().or_else(|| v.as_str()))
            .map(str::trim)
            .filter(|id| !id.is_empty() && seen.insert(*id))
            .map(str::to_owned)
            .collect(),
    )
}

crate::native::inputs::fields! {
    ClientKwargs {
        args,
        command,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        data => [],
    }
}

crate::native::inputs::assign! {
    ClientKwargs {
        set_args ["args"],
        set_command ["command"],
        set_process_env ["process_env"],
        set_select_model ["select_model"],
        set_timeout_cap ["timeout_cap"],
    }
}

crate::native::inputs::checks! {
    ClientKwargs {
        args_is_null ["args"] eq => null,
        has_command ["command"] truthy,
    }
}
