//! Pure local-model catalog processing. No probing, authentication or model loading.
use super::route_identity::normalize_route_base_url;
use crate::providers::base::hostname;
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};

fn strip_suffixes<'a>(root: &'a str, suffixes: &[&str]) -> &'a str {
    suffixes
        .iter()
        .find_map(|s| root.strip_suffix(*s))
        .unwrap_or(root)
        .trim_end_matches('/')
}

pub fn normalize_openai_base_url(base: &str) -> String {
    let base = base.trim();
    if base.starts_with(':') {
        format!("http://127.0.0.1{base}")
    } else if !base.is_empty() && !base.contains("://") {
        format!("http://{base}")
    } else {
        base.into()
    }
}

pub fn root_for_ollama_native_api(url: &str) -> String {
    let root = normalize_openai_base_url(url.trim().trim_end_matches('/'));
    strip_suffixes(&root, &["/api/tags", "/v1/models", "/api", "/v1"]).to_owned()
}

pub fn lmstudio_server_root(url: &str) -> Option<String> {
    let root = strip_suffixes(
        url.trim().trim_end_matches('/'),
        &["/api/v1", "/api", "/v1"],
    );
    (!root.is_empty()).then(|| root.to_string())
}

fn local_root(url: &str) -> Option<String> {
    let url = root_for_ollama_native_api(url);
    if url.contains(['?', '#', '@', '\\']) {
        return None;
    }
    let host = hostname(&url)?;
    let local = host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    local.then(|| normalize_route_base_url(&url))
}

pub fn same_ollama_native_root(left: &str, right: &str) -> bool {
    local_root(left).is_some_and(|l| Some(l) == local_root(right))
}

/// Reachability must be supplied by an existing, authorized local snapshot.
pub fn should_use_ollama_native_catalog(
    provider: &str,
    base: &str,
    configured: &str,
    reachable: bool,
) -> bool {
    let requested = provider.trim().to_ascii_lowercase();
    if !(matches!(
        requested.as_str(),
        "" | "custom" | "local" | "ollama" | "llamacpp" | "llama.cpp" | "llama-cpp" | "vllm"
    ) || requested.starts_with("custom:"))
    {
        return false;
    }
    let Some(root) = local_root(base) else {
        return false;
    };
    if same_ollama_native_root(base, configured) {
        return true;
    }
    if requested == "ollama" {
        return configured.trim().is_empty() || reachable;
    }
    if requested == "custom:ollama" || requested.ends_with("-ollama") {
        return true;
    }
    root.split_once("://")
        .and_then(|(_, rest)| rest.split('/').next())
        .is_some_and(|authority| authority.ends_with(":11434"))
        && reachable
}

fn first_name<'a>(item: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|&key| item[key].as_str().map(str::trim))
        .find(|s| !s.is_empty() && !s.chars().any(char::is_control))
}

pub fn parse_ollama_tags(payload: &Value) -> Option<Vec<String>> {
    let raw = payload["models"].as_array()?;
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    for row in raw {
        if !row.is_object() {
            return None;
        }
        if let Some(id) = first_name(row, &["model", "name"]).filter(|id| seen.insert(*id)) {
            ids.push(id.to_owned());
        }
    }
    if !raw.is_empty() && ids.is_empty() {
        return None;
    }
    ids.retain(|id| !id.ends_with(":cloud") && !id.ends_with("-cloud"));
    Some(ids)
}

pub fn ollama_model_supports_thinking(show: &Value) -> Option<bool> {
    Some(
        show["capabilities"]
            .as_array()?
            .iter()
            .any(|v| v.as_str() == Some("thinking")),
    )
}

pub fn lmstudio_models(payload: &Value) -> Option<Vec<String>> {
    let mut seen = BTreeSet::new();
    Some(
        payload["models"]
            .as_array()?
            .iter()
            .filter(|entry| {
                !entry["type"]
                    .as_str()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("embedding"))
            })
            .filter_map(|v| first_name(v, &["key", "id"]))
            .filter(|id| seen.insert(*id))
            .map(str::to_owned)
            .collect(),
    )
}

fn lmstudio_entry_for<'a>(payload: &'a Value, model: &str) -> Option<&'a Value> {
    payload["models"]
        .as_array()?
        .iter()
        .find(|v| v["key"] == model || v["id"] == model)
}

pub fn lmstudio_model_reasoning_options(payload: &Value, model: &str) -> Vec<String> {
    let Some(entry) = lmstudio_entry_for(payload, model) else {
        return vec![];
    };
    entry["capabilities"]["reasoning"]["allowed_options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .collect()
}

fn positive(value: &Value) -> Option<u64> {
    value.as_u64().filter(|n| *n > 0)
}
pub fn lmstudio_loaded_context(entry: &Value) -> Option<u64> {
    entry["loaded_instances"]
        .as_array()?
        .iter()
        .find_map(|row| positive(&row["config"]["context_length"]))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LMStudioLoadResult {
    pub context_length: Option<u64>,
    pub load_attempted: bool,
    pub rejected: bool,
}

/// Reconcile snapshots supplied by the owner. No model load is initiated.
pub fn lmstudio_load_result(
    model: &str,
    initial: &Value,
    target: Option<u64>,
    load_reply: Option<&Value>,
    refreshed: Option<&Value>,
) -> LMStudioLoadResult {
    let mut result = LMStudioLoadResult::default();
    let Some(entry) = lmstudio_entry_for(initial, model) else {
        return result;
    };
    if target == Some(0) {
        return result;
    }
    if target
        .zip(positive(&entry["max_context_length"]))
        .is_some_and(|(n, max)| n > max)
    {
        result.rejected = true;
        return result;
    }
    result.context_length = lmstudio_loaded_context(entry);
    if !entry["loaded_instances"]
        .as_array()
        .is_some_and(Vec::is_empty)
    {
        return result;
    }
    if let Some(reply) = load_reply {
        result.load_attempted = true;
        result.context_length = positive(&reply["load_config"]["context_length"])
            .or_else(|| lmstudio_loaded_context(lmstudio_entry_for(refreshed?, model)?));
    }
    result
}

struct Snapshot {
    root: String,
    timeout: String,
    until: f64,
    models: Option<Vec<String>>,
}

/// Allocate one per local profile. Successful empty results are distinct from failures.
#[derive(Default)]
pub struct OllamaCatalogCache(VecDeque<Snapshot>);

impl OllamaCatalogCache {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn remember(&mut self, base: &str, timeout: f64, now: f64, models: Option<Vec<String>>) {
        let Some(root) = local_root(base) else { return };
        if !now.is_finite() || !timeout.is_finite() || timeout <= 0.0 {
            return;
        }
        let timeout = format!("{timeout:.3}");
        self.0.retain(|s| {
            s.until > now
                && (s.root != root
                    || (models.is_none() && s.models.is_none() && s.timeout != timeout))
        });
        if self.0.len() >= 256 {
            if let Some(old) = self.0.pop_front() {
                self.0.retain(|s| s.root != old.root);
            }
        }
        let until = now + if models.is_some() { 300.0 } else { 30.0 };
        self.0.push_back(Snapshot {
            root,
            timeout,
            until,
            models,
        });
    }

    pub fn get(&self, base: &str, timeout: f64, now: f64) -> Option<Option<&[String]>> {
        let root = local_root(base)?;
        let key = format!("{timeout:.3}");
        self.0
            .iter()
            .find(|s| s.root == root && s.until > now && (s.models.is_some() || s.timeout == key))
            .map(|s| s.models.as_deref())
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        base_url,
        api,
        url,
    }
    ModelCfg {
        provider => "",
        base_url => "",
    }
    Config {
        base_url,
        context_length,
    }
    LoadConfig {
        context_length,
    }
}

crate::native::inputs::fields! {
    Payload {
        models,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        cached_at => 0,
        models,
    }
    Entry {
        loaded_instances,
    }
    Item {
        model,
        name || "",
    }
}

pub const OLLAMA_DEFAULT_PORT: usize = 11434;
pub const OLLAMA_LOCAL_MODELS_CACHE_TTL: usize = 300;
pub const OLLAMA_LOCAL_PROBE_FAILURE_TTL: usize = 30;
pub const OLLAMA_LOCAL_CACHE_MAX_ENTRIES: usize = 256;
pub const OLLAMA_CLOUD_CACHE_TTL: usize = 3600;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Caps {
        reasoning,
    }
    Cfg {
        url || "",
    }
    Raw {
        capabilities,
        type_field ["type"] || "",
    }
    ResponsePayload {
        load_config,
    }
    TargetEntry {
        loaded_instances,
        max_context_length,
    }
}

crate::native::inputs::required! {
    Cached {
        models,
    }
    Stale {
        models,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Caps {
        thinking ["thinking"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Cfg {
        base_url_or_api_or_url ["base_url", "api", "url"],
    }
    Item {
        model_or_name ["model", "name"],
    }
    Raw {
        key_or_id ["key", "id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        api,
        base_url,
    }
    Config {
        base_url,
        context_length,
    }
    Instance {
        config,
    }
    LoadConfig {
        context_length,
    }
    ModelCfg {
        base_url => "",
        provider => "",
    }
    Raw {
        key,
    }
    Reasoning {
        allowed_options,
    }
}

crate::native::inputs::assign! {
    LoadPayload {
        set_context_length ["context_length"],
    }
}

crate::native::inputs::normalized! {
    Cfg {
        url_strip ["url"] trim false true => "",
    }
    Item {
        name_strip ["name"] trim false true => "",
    }
    Raw {
        id_strip ["id"] trim false true => "",
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_catalog_differs_from_malformed_or_unreachable() {
        assert_eq!(parse_ollama_tags(&json!({"models":[]})), Some(vec![]));
        assert_eq!(parse_ollama_tags(&json!({"models":[{}]})), None);
        let rows = json!({"models":[{"name":"a"},{"model":"a"},{"name":"b:cloud"}]});
        assert_eq!(parse_ollama_tags(&rows).unwrap(), ["a"]);
        assert!(!should_use_ollama_native_catalog(
            "custom:ollama",
            "https://example.org",
            "",
            true
        ));
    }

    #[test]
    fn local_response_expiry_is_scoped_to_timeout_on_failure() {
        let mut cache = OllamaCatalogCache::default();
        cache.remember(":11434", 0.5, 1.0, None);
        assert_eq!(cache.get(":11434/v1", 0.5, 2.0), Some(None));
        assert_eq!(cache.get(":11434", 2.0, 2.0), None);
        assert_eq!(cache.get(":11434", 0.5, 31.0), None);
    }

    #[test]
    fn respects_existing_instance_and_explicit_context_limits() {
        let p = json!({"models":[{"type":"embedding","id":"e"},{"key":"m","max_context_length":4096,
            "loaded_instances":[{"config":{"context_length":2048}}]}]});
        assert_eq!(lmstudio_models(&p).unwrap(), ["m"]);
        assert_eq!(
            lmstudio_load_result("m", &p, None, None, None).context_length,
            Some(2048)
        );
        assert!(lmstudio_load_result("m", &p, Some(8192), None, None).rejected);
    }
}
