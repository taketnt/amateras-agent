//! Model picker inventory built from one local profile snapshot. No discovery
//! requests, credential file reads or changes to the active provider.
use super::{
    model_switch::declared_model_ids,
    models::{picker_rows, valid_model_id},
    providers::{canonical_provider, custom_provider_slug, get_label, get_provider},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const ORDER: &[&str] = &[
    "openrouter",
    "anthropic",
    "openai-codex",
    "vertex",
    "bedrock",
    "azure-foundry",
    "custom",
];
fn valid_label(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 160
        && !s.contains(['@', '?', '#', '/', '\\'])
        && !s.chars().any(char::is_control)
}
fn provider(raw: &str) -> String {
    let name = raw.trim().to_ascii_lowercase();
    canonical_provider(&name)
        .map(str::to_owned)
        .or_else(|| {
            let suffix = name.strip_prefix("custom:")?;
            (valid_label(suffix) && !suffix.contains(':')).then(|| custom_provider_slug(suffix, ""))
        })
        .unwrap_or_default()
}
fn disabled(entry: &Value) -> bool {
    entry["disabled"] == true || entry["enabled"] == false
}
fn allowed_model(id: &str) -> bool {
    valid_model_id(id) && !super::chat_catalog::is_known_non_chat_model(id)
}
fn string(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}
fn current(config: &Value) -> (String, String) {
    let model = &config["model"];
    let slug = provider(string(&model["provider"]).unwrap_or_default());
    let name = string(&model["default"])
        .or_else(|| string(&model["name"]))
        .or_else(|| string(model))
        .filter(|s| allowed_model(s))
        .unwrap_or_default();
    (slug, name.into())
}

/// Only presentation fields cross the API boundary. In particular the input
/// may contain endpoint addresses, credentials, account IDs and headers.
pub fn build_model_options_payload(
    config: &Value,
    manifest: &Value,
    include_unconfigured: bool,
) -> Value {
    let (active, model) = current(config);
    let excluded: BTreeSet<_> = config["model_catalog"]["excluded_providers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(string)
        .map(provider)
        .collect();
    let mut by_slug = BTreeMap::new();
    let mut custom_models = BTreeSet::new();
    let mut custom = vec![];
    let mut seen = BTreeSet::new();
    for row in &super::config_providers::get_compatible_custom_providers(config) {
        let key = string(&row["provider_key"]).unwrap_or_default();
        if canonical_provider(key).is_some_and(|p| p != "custom") {
            continue;
        }
        let Some(name) = string(&row["name"]).filter(|s| valid_label(s)) else {
            continue;
        };
        let slug = provider(&custom_provider_slug(name, key));
        if slug.is_empty()
            || disabled(row)
            || excluded.contains(&slug)
            || excluded.contains("custom")
            || !seen.insert(slug.clone())
        {
            continue;
        }
        let mut models = declared_model_ids(&row["models"]);
        if models.is_empty() {
            if let Some(default) = string(&row["default_model"]).or_else(|| string(&row["model"])) {
                models.push(default.into());
            }
        }
        if active == slug && models.is_empty() {
            models.push(model.clone());
        }
        models.retain(|s| allowed_model(s));
        if slug != "custom:openrouter"
            && !row["base_url"].as_str().is_some_and(|url| {
                crate::providers::base::hostname(url).is_some_and(|host| host == "openrouter.ai")
            })
        {
            custom_models.extend(models.iter().map(|s| s.to_lowercase()));
        }
        let mut display = json!({"slug":slug,"name":name,"is_current":slug==active,"is_user_defined":true,"source":"custom","models":models,"total_models":models.len(),"configured":true});
        decorate(&mut display, row, &Value::Null);
        custom.push(display);
    }
    for row in picker_rows(config, manifest) {
        let slug = row.slug;
        if excluded.contains(slug) {
            continue;
        }
        let entry = &config["providers"][slug];
        let configured = entry.is_object()
            && !disabled(entry)
            && entry.as_object().is_some_and(|m| !m.is_empty());
        if !configured && !row.is_current && !include_unconfigured {
            continue;
        }
        let mut models = if configured {
            row.models
        } else if row.is_current && !model.is_empty() {
            row.models.into_iter().filter(|s| s == &model).collect()
        } else {
            vec![]
        };
        if slug == "openrouter" {
            models.retain(|id| !custom_models.contains(&id.to_lowercase()));
        }
        let mut display = json!({"slug":slug,"name":get_label(slug).unwrap_or(slug),"is_current":row.is_current,
            "is_user_defined":false,"models":models,"total_models":models.len(),
            "has_explicit_models":row.has_explicit_models,"source":if configured{"config"}else if row.is_current{"configured-current"}else{"canonical"},
            "configured":configured});
        if !configured {
            display["authenticated"] = false.into();
        }
        if let Ok(profile) = get_provider(slug) {
            let p = profile.as_mapping();
            let aliases: Vec<_> = p["aliases"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(string)
                .filter(|a| canonical_provider(a) == Some(slug))
                .collect();
            if !aliases.is_empty() {
                display["aliases"] = json!(aliases);
            }
            display["auth_type"] = json!(string(&p["auth_type"]).unwrap_or("api_key"));
            let key = p["env_vars"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(string)
                .find(|k| k.ends_with("_KEY") || k.ends_with("_TOKEN"));
            if let Some(k) = key {
                display["key_env"] = k.into();
            }
        }
        decorate(&mut display, entry, &manifest["providers"][slug]);
        by_slug.insert(slug, display);
    }
    let mut providers: Vec<_> = ORDER
        .iter()
        .filter_map(|slug| by_slug.remove(slug))
        .collect();
    providers.extend(custom);
    json!({"model":model,"provider":active,"providers":providers})
}

/// Prefer explicit provider metadata over the cached catalog. Numeric and
/// boolean fields are selected individually, never copied wholesale.
fn decorate(row: &mut Value, entry: &Value, block: &Value) {
    fn index(values: &Value) -> BTreeMap<&str, &Value> {
        values
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let id = string(&item["id"]).or_else(|| string(&item["name"]))?;
                Some((id, item))
            })
            .collect()
    }
    let catalog = index(&block["models"]);
    let configured = index(&entry["models"]);
    let mut caps = json!({});
    let mut labs: BTreeMap<&str, Vec<(usize, &str)>> = BTreeMap::new();
    let models = row["models"].as_array().expect("model list");
    for (pos, m) in models.iter().enumerate() {
        let Some(id) = m.as_str() else { continue };
        let data = configured.get(id).copied().unwrap_or(&entry["models"][id]);
        let cached = catalog.get(id).copied().unwrap_or(&Value::Null);
        let flag = |key: &str, default| {
            [data, &data["capabilities"], cached, &cached["capabilities"]]
                .into_iter()
                .find_map(|v| {
                    v[key]
                        .as_bool()
                        .or_else(|| v[format!("supports_{key}")].as_bool())
                })
                .unwrap_or(default)
        };
        let reasoning = flag("reasoning", true);
        let fast = flag("fast", flag("fast_mode", false));
        let mut info = json!({"reasoning":reasoning,"fast":fast});
        if reasoning {
            let levels = data["reasoning_efforts"]
                .as_array()
                .or_else(|| cached["reasoning_efforts"].as_array());
            let mut list = vec![];
            for level in levels.into_iter().flatten().filter_map(string) {
                if matches!(
                    level,
                    "none"
                        | "minimal"
                        | "low"
                        | "medium"
                        | "high"
                        | "xhigh"
                        | "max"
                        | "ultra"
                        | "persistent"
                ) && !list.contains(&level)
                {
                    list.push(level);
                }
            }
            if !list.is_empty() {
                info["reasoning_efforts"] = json!(list);
            }
            if flag("can_disable_reasoning", false) {
                info["can_disable_reasoning"] = true.into();
            }
        }
        if let Some(window) = [data, cached]
            .into_iter()
            .find_map(|o| {
                o["context_window"]
                    .as_u64()
                    .or_else(|| o["context_length"].as_u64())
            })
            .filter(|n| *n > 0)
        {
            info["context_window"] = window.into();
        }
        caps[id] = info;
        if row["slug"] == "openrouter" {
            let lab = id.split_once('/').map_or("", |(lab, _)| lab);
            labs.entry(lab)
                .or_default()
                .push((pos, string(&cached["release_date"]).unwrap_or("")));
        }
    }
    let mut featured = vec![];
    if labs.len() > 1 && !labs.contains_key("") {
        for entries in labs.values_mut() {
            entries.sort_by(|a, b| b.1.cmp(a.1));
            featured.extend(entries.iter().take(5).map(|(i, _)| *i));
        }
        featured.sort_unstable();
    }
    row["featured_models"] =
        Value::Array(featured.into_iter().map(|i| models[i].clone()).collect());
    row["capabilities"] = caps;
}

/// Read the profile afresh on each request. Refresh is local only and
/// never reaches a provider or an authentication endpoint.
pub fn load_model_options(
    home: &std::path::Path,
    include_unconfigured: bool,
) -> Result<Value, &'static str> {
    let config =
        super::config_backend::read_config_doc(home).map_err(|_| "model_options_unavailable")?;
    let manifest = super::model_catalog::get_catalog(home).unwrap_or_default();
    Ok(build_model_options_payload(
        &config,
        &manifest,
        include_unconfigured,
    ))
}
