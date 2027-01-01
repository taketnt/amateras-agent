//! Shared catalog helpers only. Prices, account usage and live catalog fetches are excluded.
use super::models_catalog_static::canonical_provider;
use crate::providers::Registry;
use crate::utils::text::strip_ansi;
use serde_json::Value;
use std::collections::BTreeMap;

pub fn strip_v1(url: &str) -> &str {
    let url = url.trim_end_matches('/');
    url.strip_suffix("/v1").unwrap_or(url).trim_end_matches('/')
}

pub fn display_text(value: &Value, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    let s: String = strip_ansi(value.as_str().unwrap_or("")).chars()
        .filter(|c| !matches!(*c,'\u{e0000}'..='\u{e007f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200b}'..='\u{200f}'))
        .filter(|c| !c.is_control() || c.is_whitespace()).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= limit {
        return s;
    }
    let short: String = s.chars().take(limit - 1).collect();
    format!("{}…", short.trim_end())
}

pub fn resolve_pricing_provider(
    provider: &str,
    url: &str,
    registry: &Registry,
) -> Option<&'static str> {
    if provider.trim().to_ascii_lowercase().starts_with("custom:") {
        if url.is_empty() || url.contains(['?', '#', '@']) {
            return None;
        }
        return canonical_provider(registry.profile_for_host(url, true)?.name());
    }
    canonical_provider(provider)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogItem {
    pub name: String,
    pub generation: bool,
    pub tools: Option<bool>,
}

/// Retain only the metadata needed by a picker, never the original payload.
pub fn catalog_items(payload: &Value) -> BTreeMap<String, CatalogItem> {
    let mut catalog = BTreeMap::new();
    for row in payload["data"].as_array().into_iter().flatten() {
        let Some(id) = row["id"]
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control))
        else {
            continue;
        };
        let tools = row["supported_parameters"]
            .as_array()
            .map(|a| a.iter().any(|v| v.as_str() == Some("tools")));
        catalog.insert(
            id.to_owned(),
            CatalogItem {
                name: display_text(&row["name"], 64),
                generation: super::chat_catalog::catalog_item_is_generation(row),
                tools,
            },
        );
    }
    catalog
}

/// Scope each instance to a single local profile. Keys are provider IDs, never credentials.
#[derive(Default)]
pub struct CatalogCache {
    entries: BTreeMap<&'static str, (Option<f64>, BTreeMap<String, CatalogItem>)>,
}

impl CatalogCache {
    pub fn remember(&mut self, provider: &str, payload: &Value, now: f64, ttl: Option<f64>) {
        let Some(key) = canonical_provider(provider) else {
            return;
        };
        if key == "custom" || !now.is_finite() || ttl.is_some_and(|t| !t.is_finite() || t < 0.0) {
            return;
        }
        self.entries
            .retain(|_, (expires, _)| expires.is_none_or(|at| at > now));
        let catalog = catalog_items(payload);
        let expires = if catalog.is_empty() {
            Some(now + 120.0)
        } else {
            ttl.filter(|n| *n > 0.0).map(|n| now + n)
        };
        self.entries.insert(key, (expires, catalog));
    }

    pub fn cached_catalog(
        &self,
        provider: &str,
        now: f64,
    ) -> Option<&BTreeMap<String, CatalogItem>> {
        let (expires, items) = self.entries.get(canonical_provider(provider)?)?;
        (now.is_finite() && expires.is_none_or(|at| now < at)).then_some(items)
    }

    pub fn fetch_suppressed(&self, provider: &str, now: f64) -> bool {
        self.cached_catalog(provider, now)
            .is_some_and(BTreeMap::is_empty)
    }
}

crate::native::inputs::fields! {
    Metadata {
        pricing,
    }
    Payload {
        usage_basis,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        cost,
    }
    Item {
        id,
        is_free ["isFree"],
        metadata || {},
        name,
        pricing,
    }
    State {
        inference_base_url,
    }
}

pub const FAILED_CATALOG_TTL_SECONDS: f64 = 120.0;
pub const USAGE_BASIS_TEXT_MAX: usize = 64;

crate::native::inputs::fields! {
    @module runtime_inputs;
    OrigEntry {
        completion,
        prompt,
    }
    Value {
        model_id,
        name,
    }
}

crate::native::inputs::required! {
    Cost {
        cache_read,
    }
    Entry {
        completion,
        prompt,
    }
    Item {
        id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    OrigEntry {
        prompt_or_completion ["prompt", "completion"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cost {
        cache_read,
        input,
        output,
    }
    Creds {
        base_url => "",
    }
    OrigDict {
        completion,
        prompt,
    }
    Pricing {
        original,
    }
}

crate::native::inputs::edits! {
    Entry {
        pop_input_cache_read remove ["input_cache_read"] => null,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_generation ["generation"] => true,
        set_name ["name"],
        set_original ["original"],
        set_prompt ["prompt"],
        set_tools ["tools"] => false,
        set_usage_multiplier ["usage_multiplier"],
    }
    Row {
        set_input_cache_read ["input_cache_read"],
    }
}

crate::native::inputs::checks! {
    Cost {
        has_cache_read ["cache_read"] truthy,
    }
    Item {
        has_is_free ["isFree"] truthy,
    }
    OrigEntry {
        has_completion ["completion"] truthy,
        has_prompt ["prompt"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn retains_only_display_metadata() {
        let rows = catalog_items(
            &json!({"data":[null,{"id":"x","name":" a\n b ","supported_parameters":["tools"]}]}),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows["x"].name, "a b");
        assert_eq!(rows["x"].tools, Some(true));
        assert_eq!(display_text(&json!("あいう"), 2), "あ…");
    }

    #[test]
    fn empty_results_expire() {
        let mut cache = CatalogCache::default();
        cache.remember("openrouter", &Value::Null, 0.0, None);
        assert!(cache.fetch_suppressed("openrouter", 119.0));
        assert!(!cache.fetch_suppressed("openrouter", 120.0));
        assert_eq!(strip_v1("https://example.org/v1/"), "https://example.org");
    }
}
