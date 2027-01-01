//! Catalog selection from static rows, the local manifest and explicit configuration.
use super::{
    chat_catalog::{is_known_non_chat_model, without_generation_models},
    model_catalog::block_ids,
    model_search::model_alias_canonical,
    model_switch_providers::{list_picker_providers, PickerRow},
    models_catalog_static::models_for,
    providers::canonical_provider,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub fn parse_model_input(raw: &str, current: &str, custom_ids: &[String]) -> (String, String) {
    let text = raw.trim();
    if let Some((prefix, tail)) = text.split_once(':') {
        let tail = tail.trim();
        if let Some(provider) = canonical_provider(prefix).filter(|_| !tail.is_empty()) {
            if prefix.trim().eq_ignore_ascii_case("custom") {
                let lower = text.to_ascii_lowercase();
                let found = custom_ids
                    .iter()
                    .filter(|s| s.to_ascii_lowercase().starts_with("custom:"))
                    .filter(|s| lower.starts_with(&format!("{}:", s.to_ascii_lowercase())))
                    .max_by_key(|s| s.len());
                if let Some(id) = found {
                    return (id.clone(), text[id.len() + 1..].trim().to_owned());
                }
            }
            return (provider.to_owned(), tail.to_owned());
        }
    }
    (current.to_owned(), text.to_owned())
}

pub fn merge_unique(mut primary: Vec<String>, secondary: Vec<String>) -> Vec<String> {
    let mut seen: BTreeSet<_> = primary.iter().map(|s| model_alias_canonical(s)).collect();
    for id in secondary {
        if seen.insert(model_alias_canonical(&id)) {
            primary.push(id);
        }
    }
    primary
}

pub fn anthropic_next_cursor(page: &Value, seen: &mut BTreeSet<String>) -> Option<String> {
    if page["has_more"] != true {
        return None;
    }
    let cursor = page["last_id"].as_str().filter(|s| !s.is_empty())?;
    seen.insert(cursor.to_owned()).then(|| cursor.to_owned())
}

pub fn static_catalog(provider: &str) -> Vec<String> {
    canonical_provider(provider)
        .map(models_for)
        .unwrap_or_default()
}

pub fn provider_model_ids(provider: &str, manifest: &Value) -> Vec<String> {
    let curated = block_ids(manifest, provider)
        .into_iter()
        .map(|(id, _)| id.to_owned())
        .collect();
    without_generation_models(merge_unique(curated, static_catalog(provider)))
}

pub fn picker_rows(config: &Value, manifest: &Value) -> Vec<PickerRow> {
    let available: BTreeMap<String, Vec<String>> = crate::providers::ADOPTED_PROVIDERS
        .iter()
        .map(|&p| (p.to_owned(), provider_model_ids(p, manifest)))
        .collect();
    let mut rows = list_picker_providers(config, &available, None);
    for row in &mut rows {
        row.models
            .retain(|id| !is_known_non_chat_model(id) && valid_model_id(id));
        row.total_models = row.models.len();
    }
    rows
}

pub fn valid_model_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 512
        && !id.contains("://")
        && !id.contains(['?', '#', '@', '\\', ','])
        && !id.chars().any(|c| c.is_control() || c.is_whitespace())
}

crate::hermes_cli::config::readers! {
    Config {
        providers => {},
        custom_providers => [],
    }
    ProviderCfg {
        key_env,
        api_key_env,
        base_url => "",
        api => "",
        url => "",
        api_key => "",
        extra_headers => {},
    }
}

crate::native::records::snapshot! {
    pub struct OpenRouterSnapshot {
        curated: Vec<(String, String)>,
        in_ttl: bool,
        matches_manifest: bool,
    }
}

pub fn lookup_opencode_family_paths(key: &str) -> Option<&'static str> {
    match key {
        "opencode-zen" => Some("/zen"),
        "opencode-go" => Some("/zen/go"),
        _ => None,
    }
}

pub fn matches_relay_aware_catalog_fetchers(value: &str) -> bool {
    matches!(value, "openai" | "openai-api")
}

pub fn matches_deepinfra_surface_tags(value: &str) -> bool {
    matches!(
        value,
        "chat" | "embed" | "image-gen" | "tts" | "stt" | "video-gen"
    )
}

pub const ORDERED_OPENCODE_FAMILIES: &[&str] = &["opencode-go", "opencode-zen"];

crate::native::inputs::fields! {
    Metadata {
        tags,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        data => [],
    }
    Entry {
        at,
        base_url,
        completion => "",
        data,
        fallback,
        fp,
        generation,
        inference_base_url || "",
        model_name ["modelName"],
        models,
        native_catalog,
        original,
        prompt => "",
        tools,
        ts => 0,
    }
    Item {
        metadata,
        pricing,
        supported_parameters,
    }
    Result {
        models,
    }
    State {
        portal_base_url || "",
    }
    Status {
        configured,
        logged_in,
    }
}

pub const FREE_TIER_CACHE_TTL: usize = 180;
pub const ANTHROPIC_MODELS_MAX_PAGES: usize = 20;
pub const PROVIDER_MODELS_CACHE_TTL: usize = 3600;
pub const PROVIDER_MODELS_STALE_SERVE_MAX: usize = 7 * 24 * 3600;
pub const PROVIDER_MODELS_FALLBACK_TTL: usize = 60;
pub const PROBE_NEG_TTL: f64 = 60.0;
pub const DEEPINFRA_CATALOG_NEG_TTL: f64 = 60.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        fallback,
    }
    LiveItem {
        pricing,
    }
    Runtime {
        base_url || "",
    }
    Section {
        base_url,
    }
}

crate::native::inputs::required! {
    Entry {
        at,
        models,
    }
    Item {
        id,
    }
    Route {
        base_url,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Base {
        codex ["codex"],
        fable_ ["fable-"],
        opus_ ["opus-"],
    }
    Params {
        tools ["tools"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        base_url_or_inference_base_url ["base_url", "inference_base_url"],
    }
    Status {
        logged_in_or_configured ["logged_in", "configured"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        custom_providers => [],
        providers => {},
    }
    Obj {
        curated,
        fetched_at => 0,
        manifest_at,
    }
    Page {
        has_more,
        last_id,
    }
    ProviderCfg {
        api => "",
        base_url => "",
        key_env,
        url => "",
    }
}

crate::native::inputs::assign! {
    Params {
        set_after_id ["after_id"],
    }
}

crate::native::inputs::checks! {
    Entry {
        native_catalog_is_true ["native_catalog"] eq => true,
        tools_is_false ["tools"] eq => false,
    }
    Page {
        has_more_is_not_true ["has_more"] ne => true,
    }
}

crate::native::inputs::normalized! {
    Creds {
        base_url_strip ["base_url"] trim true true => "",
    }
    Entry {
        inference_base_url_strip ["inference_base_url"] trim false true => "",
    }
    Item {
        id_strip ["id"] trim true true => "",
    }
    ModelCfg {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Runtime {
        base_url_strip ["base_url"] trim true true => "",
    }
    State {
        portal_base_url_strip ["portal_base_url"] trim true true => "",
    }
}

pub fn pick_silent_default_model<'a>(models: &'a [String], preferred: Option<&str>) -> &'a str {
    let ids = || {
        models
            .iter()
            .map(String::as_str)
            .filter(|m| !m.trim().is_empty())
    };
    ids()
        .find(|id| Some(*id) == preferred)
        .or_else(|| {
            ids().find(|id| {
                let leaf = id
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                !["claude-opus", "claude-fable"]
                    .iter()
                    .any(|prefix| leaf == *prefix || leaf.starts_with(&format!("{prefix}-")))
            })
        })
        .or_else(|| ids().next())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn longest_custom_id_wins_and_colons_survive() {
        let ids = ["custom:lab".into(), "custom:lab:local".into()];
        assert_eq!(
            parse_model_input("custom:lab:local:q:8", "custom", &ids),
            ("custom:lab:local".into(), "q:8".into())
        );
        assert_eq!(
            parse_model_input("q:8", "custom", &ids),
            ("custom".into(), "q:8".into())
        );
    }

    #[test]
    fn cursor_repeats_stop_pagination() {
        let page = json!({"has_more":true,"last_id":"a"});
        let mut seen = BTreeSet::new();
        assert_eq!(
            anthropic_next_cursor(&page, &mut seen).as_deref(),
            Some("a")
        );
        assert_eq!(anthropic_next_cursor(&page, &mut seen), None);
    }

    #[test]
    fn catalog_order_and_normalized_duplicates() {
        assert_eq!(
            merge_unique(vec!["First".into()], vec!["first".into(), "Second".into()]),
            vec!["First", "Second"]
        );
        assert!(static_catalog("openai").is_empty());
    }
}
