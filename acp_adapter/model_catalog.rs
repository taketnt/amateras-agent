//! Explicit, preconfigured model inventory only. Never refresh accounts or probe endpoints.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const ACP_MAX_MODELS_PER_PROVIDER: usize = 200;
pub fn encode_model_choice(provider: &str, model: &str) -> String {
    let p = provider.trim().to_ascii_lowercase();
    let m = model.trim();
    if m.is_empty() || p.is_empty() {
        m.into()
    } else {
        format!("{p}:{m}")
    }
}
fn normalized(p: &str) -> String {
    match p.trim().to_ascii_lowercase().as_str() {
        "codex" | "openai-codex" => "openai-codex".into(),
        "ollama" => "custom:ollama".into(),
        s => s.into(),
    }
}
fn permitted(p: &str, allow: &BTreeSet<String>) -> bool {
    !p.is_empty() && !p.contains("nous") && allow.contains(p)
}
pub fn fallback_model_state(
    model: &str,
    provider: &str,
    allow: &BTreeSet<String>,
    requires_discovery: bool,
) -> Option<Value> {
    let p = normalized(provider);
    if model.trim().is_empty() || !permitted(&p, allow) {
        return None;
    }
    let choice = encode_model_choice(&p, model);
    let available = if requires_discovery {
        vec![]
    } else {
        vec![json!({"modelId":choice,"name":model})]
    };
    Some(json!({"availableModels":available,"currentModelId":choice}))
}
pub fn build_model_state(
    model: &str,
    provider: &str,
    base_url: &str,
    rows: &[Value],
    named: &[Value],
    allow: &BTreeSet<String>,
    requires_discovery: bool,
) -> Option<Value> {
    let mut current = normalized(provider);
    let base = base_url.trim().trim_end_matches('/');
    let all = || rows.iter().chain(named);
    for entry in all() {
        let slug = normalized(entry["slug"].as_str().unwrap_or(""));
        if !base.is_empty()
            && entry["api_url"]
                .as_str()
                .is_some_and(|s| s.trim().trim_end_matches('/') == base)
            && slug.strip_prefix("custom:") == Some(current.as_str())
            && permitted(&slug, allow)
        {
            current = slug;
        }
    }
    let empty: BTreeSet<_> = all()
        .filter(|r| r["native_catalog_empty"] == true)
        .filter_map(|r| r["slug"].as_str().map(normalized))
        .collect();
    let mut choices = Vec::new();
    let mut seen = BTreeSet::new();
    let mut count = BTreeMap::new();
    for entry in all() {
        let p = normalized(entry["slug"].as_str().unwrap_or(""));
        if !permitted(&p, allow) || empty.contains(&p) || entry["configured"] == false {
            continue;
        }
        let label = entry["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&p);
        let n = count.entry(p.clone()).or_insert(0usize);
        for row in entry["models"].as_array().into_iter().flatten() {
            if *n >= ACP_MAX_MODELS_PER_PROVIDER {
                break;
            }
            let Some(m) = row
                .as_str()
                .or_else(|| row["id"].as_str())
                .or_else(|| row["model"].as_str())
                .or_else(|| row["name"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let id = encode_model_choice(&p, m);
            if !seen.insert(id.clone()) {
                continue;
            }
            *n += 1;
            let marker = if current == p && model.trim() == m {
                " • current"
            } else {
                ""
            };
            choices.push(json!({"modelId":id,"name":format!("{label} · {m}"),"description":format!("Provider: {label}{marker}")}));
        }
    }
    let no_current = empty.contains(&current);
    let mut selected = if no_current || !permitted(&current, allow) {
        String::new()
    } else {
        encode_model_choice(&current, model)
    };
    if !selected.is_empty() && !requires_discovery && !seen.contains(&selected) {
        choices.insert(0,json!({"modelId":selected,"name":format!("{current} · {model}"),"description":format!("Provider: {current} • current")}));
    }
    if selected.is_empty() && !no_current {
        selected = choices.first()?["modelId"].as_str()?.into();
    }
    Some(json!({"availableModels":choices,"currentModelId":selected}))
}

crate::hermes_cli::config::readers! {
    Cfg {
        providers,
    }
}

crate::native::inputs::fields! {
    Payload {
        providers || [],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        api_mode,
        models,
    }
    Row {
        api_url || "",
        is_user_defined,
        models,
        name || "",
        native_catalog_empty,
        slug || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelEntry {
        id,
        model,
        name,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelEntry {
        id_or_model_or_name ["id", "model", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        providers,
    }
    Entry {
        key_env,
    }
}

crate::native::inputs::checks! {
    Row {
        has_is_user_defined ["is_user_defined"] truthy,
        has_native_catalog_empty ["native_catalog_empty"] truthy,
    }
}

crate::native::inputs::normalized! {
    Row {
        api_url_strip ["api_url"] trim true true => "",
        name_strip ["name"] trim true true => "",
        slug_strip_lower ["slug"] trim_lower true true => "",
    }
}
