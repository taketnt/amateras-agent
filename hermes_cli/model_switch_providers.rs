//! Picker projection from supplied local metadata. No credential discovery.
use super::{
    model_retirement::model_retirement,
    model_switch::{declared_model_ids, entry_models_discovered, models_config_is_allowlist},
    providers::canonical_provider,
};
use crate::providers::ADOPTED_PROVIDERS;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub fn approved_provider(raw: &str) -> Option<&'static str> {
    canonical_provider(raw).filter(|name| ADOPTED_PROVIDERS.contains(name))
}

pub fn discovered_catalog_stale(entry: &Value, model_ids: &[String]) -> bool {
    match &entry["models"] {
        Value::Object(m) => {
            entry_models_discovered(entry)
                && (m
                    .get("__discovered_model_catalog__")
                    .is_some_and(|v| v == true)
                    || m.keys().ne(model_ids.iter()))
        }
        Value::Array(a) => {
            !a.iter().any(Value::is_object)
                && a.iter()
                    .map(Value::as_str)
                    .ne(model_ids.iter().map(|s| Some(s.as_str())))
        }
        _ => true,
    }
}

pub fn cap_models(ids: &mut Vec<String>, max_models: Option<usize>, slug: &str) {
    if let Some(limit) = max_models {
        if limit == 0 || slug != "openrouter" {
            ids.truncate(limit);
        }
    }
}

pub fn user_alias_table(config: &Value, reserved: &[&str]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (nested, aliases) in [
        (false, &config["model_aliases"]),
        (true, &config["model"]["aliases"]),
    ] {
        for (name, entry) in aliases.as_object().into_iter().flatten() {
            let key = name.trim().to_ascii_lowercase();
            if key.is_empty() || nested && reserved.contains(&key.as_str()) {
                continue;
            }
            let model = if nested && entry.is_string() {
                entry
            } else {
                &entry["model"]
            };
            if let Some(id) = model.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                out.entry(key).or_insert_with(|| id.to_owned());
            }
        }
    }
    out
}

#[derive(Debug, PartialEq)]
pub struct PickerRow {
    pub slug: &'static str,
    pub is_current: bool,
    pub models: Vec<String>,
    pub total_models: usize,
    pub has_explicit_models: bool,
}

/// The host supplies only approved, already available provider names and model IDs.
pub fn list_picker_providers(
    config: &Value,
    available: &BTreeMap<String, Vec<String>>,
    max_models: Option<usize>,
) -> Vec<PickerRow> {
    let current = config["model"]["provider"]
        .as_str()
        .and_then(approved_provider);
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for (key, catalog) in available {
        let Some(slug) = approved_provider(key) else {
            continue;
        };
        if !seen.insert(slug) {
            continue;
        }
        let entry = &config["providers"][slug];
        if entry["enabled"] == false || entry["disabled"] == true {
            continue;
        }
        let is_current = current == Some(slug);
        let explicit = models_config_is_allowlist(&entry["models"], entry_models_discovered(entry));
        let mut models = declared_model_ids(&entry["models"]);
        if !explicit {
            if is_current {
                if let Some(active) = config["model"]["default"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    models.insert(0, active.to_owned());
                }
            }
            models.extend(catalog.iter().cloned());
        }
        for chain in models.clone() {
            if chain.contains(',') {
                models.extend(chain.split(',').map(str::trim).map(str::to_owned));
            }
        }
        let mut unique = BTreeSet::new();
        models.retain(|m| {
            !m.trim().is_empty()
                && !m.chars().any(char::is_control)
                && unique.insert(m.to_ascii_lowercase())
                && model_retirement(slug, m).is_none()
        });
        let total_models = models.len();
        cap_models(&mut models, max_models, slug);
        rows.push(PickerRow {
            slug,
            is_current,
            models,
            total_models,
            has_explicit_models: explicit,
        });
    }
    rows.sort_by_key(|row| !row.is_current);
    rows
}

crate::hermes_cli::config::readers! {
    Cfg {
        custom_providers,
        model_aliases,
        model,
    }
    ModelCfg {
        provider,
        auth_mode,
        base_url,
        aliases,
    }
    EpCfg {
        name,
        api_mode,
        default_model => "",
        model => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        api_mode,
        discover_models => true,
        models,
        models_discovered,
        transport || "",
        url => "",
    }
    Row {
        is_current,
        models || [],
        native_catalog_empty,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        custom_providers || [],
    }
    CfgModel {
        base_url || "",
        name => "",
        provider || "",
    }
    Existing {
        discovered_model_catalog__ ["__discovered_model_catalog__"],
    }
    ExtStatus {
        configured,
        logged_in,
    }
    LocalRow {
        slug || "",
    }
    ModelCfg {
        base_url || "",
        provider || "",
    }
    Value {
        model || "",
    }
}

crate::native::inputs::required! {
    Entry {
        base_url,
    }
    Grp {
        aliases,
        api_mode,
        api_url,
        discover_models,
        discovery_allowed,
        has_explicit_models,
        models,
        name,
        raw_names,
        slug,
    }
    LocalRow {
        models,
    }
    TierRow {
        models,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Curated {
        lmstudio ["lmstudio"],
        ollama_cloud ["ollama-cloud"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        api_mode_or_transport ["api_mode", "transport"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model,
        model_aliases,
    }
    Configured {
        models,
    }
    Entry {
        key_cmd => "",
        provider_key || "",
    }
    EpCfg {
        default_model => "",
        model => "",
        name,
    }
    Grp {
        api_mode,
        discover_models => true,
        has_explicit_models,
    }
    Marker {
        code || "",
    }
    ModelCfg {
        aliases,
    }
    Pdata {
        env => [],
    }
    State {
        tokens,
    }
    UserProviders {
        lmstudio,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_custom_providers ["custom_providers"],
    }
    Curated {
        set_lmstudio ["lmstudio"],
        set_ollama_cloud ["ollama-cloud"],
        set_openrouter ["openrouter"],
    }
    Entry {
        set_models ["models"],
        set_models_discovered ["models_discovered"] => true,
    }
    Grp {
        set_discover_models ["discover_models"],
        set_has_explicit_models ["has_explicit_models"] => true,
        set_models ["models"],
        set_slug ["slug"],
    }
    LocalRow {
        set_models ["models"],
    }
    Out {
        set_free_tier_row ["free_tier_row"] => true,
        set_models ["models"],
        set_name ["name"],
        set_total_models ["total_models"] => 1,
    }
    Row {
        set_models ["models"],
        set_total_models ["total_models"],
    }
}

crate::native::inputs::checks! {
    Entry {
        models_discovered_is_true ["models_discovered"] eq => true,
    }
    Row {
        has_is_current ["is_current"] truthy,
        has_native_catalog_empty ["native_catalog_empty"] truthy,
    }
}

crate::native::inputs::normalized! {
    CfgModel {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Entry {
        model_strip ["model"] trim false true => "",
        provider_key_strip ["provider_key"] trim true true => "",
        transport_strip_lower ["transport"] trim_lower false true => "",
        url_strip ["url"] trim false false => "",
    }
    Grp {
        name_strip_lower ["name"] trim_lower true true => "",
    }
    Marker {
        code_strip_lower ["code"] trim_lower true true => "",
    }
    ModelCfg {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Value {
        model_strip ["model"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn aliases_are_model_ids_only() {
        let cfg = json!({"model_aliases":{"X":{"model":"first","headers":{"x":"ignore"}}},
            "model":{"aliases":{"x":"second","y":"skip"}}});
        assert_eq!(
            user_alias_table(&cfg, &["y"]),
            BTreeMap::from([("x".into(), "first".into())])
        );
    }

    #[test]
    fn respect_user_catalog_and_disable() {
        let cfg =
            json!({"providers":{"anthropic":{"models":["a","A"]},"custom":{"enabled":false}}});
        let available = BTreeMap::from([
            ("anthropic".into(), vec!["b".into()]),
            ("custom".into(), vec![]),
            ("unknown".into(), vec![]),
        ]);
        let rows = list_picker_providers(&cfg, &available, None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].models, ["a"]);
    }
}
