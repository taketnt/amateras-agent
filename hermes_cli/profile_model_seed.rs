//! Select a single model and its endpoint without loading environment credentials.
use crate::providers::{base::hostname, ADOPTED_PROVIDERS};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub type Aliases = BTreeSet<String>;

fn norm(s: &str) -> String {
    s.trim().to_lowercase().replace(' ', "-")
}

fn aliases(v: &Value, key: &str) -> Aliases {
    let mut set = Aliases::new();
    if !v.is_object() {
        return set;
    }
    let key = if key.is_empty() {
        v["provider_key"].as_str().unwrap_or("")
    } else {
        key
    };
    for item in [key, v["name"].as_str().unwrap_or("")] {
        let id = norm(item);
        if !id.is_empty() {
            set.insert(item.trim().to_lowercase());
            set.insert(format!("custom:{id}"));
            if let Some(suffix) = id.strip_prefix("custom:").filter(|s| !s.is_empty()) {
                set.insert(suffix.to_owned());
            }
            set.insert(id);
        }
    }
    set
}

fn safe_copy(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut out = json!({});
            for (key, value) in map {
                let field = key.to_ascii_lowercase().replace('-', "_");
                if [
                    "api_key",
                    "apikey",
                    "key_env",
                    "secret",
                    "password",
                    "cookie",
                    "token",
                    "credential",
                    "authorization",
                    "header",
                    "private_key",
                    "access_key",
                ]
                .iter()
                .any(|s| field.contains(*s))
                {
                    continue;
                }
                if matches!(
                    field.as_str(),
                    "url" | "api" | "base_url" | "baseurl" | "api_base"
                ) {
                    let Some(url) = value.as_str() else { continue };
                    if url.contains(['?', '@', '#'])
                        || (hostname(url).is_none() && !url.starts_with('$'))
                    {
                        continue;
                    }
                }
                out[key.as_str()] = safe_copy(value);
            }
            out
        }
        Value::Array(rows) => Value::Array(rows.iter().map(safe_copy).collect()),
        _ => v.clone(),
    }
}

fn expanded(v: &Value, expand: &impl Fn(&str) -> String, freeze: bool) -> Value {
    let mut out = v.clone();
    for key in [
        "name",
        "provider_key",
        "enabled",
        "api",
        "base_url",
        "baseUrl",
        "url",
    ] {
        if freeze && !matches!(key, "name" | "provider_key" | "enabled") {
            continue;
        }
        if let Some(raw) = v[key].as_str() {
            out[key] = json!(expand(raw));
        }
    }
    out
}

fn usable(v: &Value) -> bool {
    v["enabled"] != false
        && !matches!(
            v["enabled"].as_str().map(norm).as_deref(),
            Some("false" | "0" | "no" | "off")
        )
        && ["api", "url", "base_url", "baseUrl"]
            .iter()
            .filter_map(|k| v[*k].as_str())
            .find(|s| !s.is_empty())
            .is_some_and(|url| !url.contains(['?', '#', '@']) && hostname(url).is_some())
}

/// expand must be limited to non-secret routing variables of the source profile.
fn select(source: &Value, expand: &impl Fn(&str) -> String, freeze: bool) -> (Value, Aliases) {
    let model = &source["model"];
    let empty = Aliases::new();
    if (!model.is_object() && !model.is_string())
        || model.as_object().is_some_and(|m| m.is_empty())
        || model == ""
    {
        return (json!({}), empty);
    }
    let mut seed = json!({"model":safe_copy(model)});
    let Some(raw) = model["provider"].as_str() else {
        return (seed, empty);
    };
    let requested = expand(raw);
    let id = norm(&requested);
    if id.is_empty() || id == "auto" {
        return (seed, empty);
    }
    let builtin = ADOPTED_PROVIDERS.contains(&id.as_str());
    let keyed = source["providers"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (Some(k.as_str()), v));
    let legacy = source["custom_providers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| (None, v));
    for (key, row) in keyed.chain(legacy) {
        if !row.is_object() || (builtin && key.is_none_or(|k| norm(k) != id)) {
            continue;
        }
        let view = expanded(row, expand, false);
        let names = aliases(&view, key.unwrap_or_default());
        if !names.contains(&id) || !usable(&view) {
            continue;
        }
        let entry = if freeze {
            expanded(row, expand, true)
        } else {
            row.clone()
        };
        if let Some(k) = key {
            seed["providers"] = json!({(k):safe_copy(&entry)});
        } else {
            seed["custom_providers"] = json!([safe_copy(&entry)]);
        }
        return (seed, names);
    }
    if builtin {
        let exact = &source["providers"][requested.as_str()];
        if exact.is_object() {
            seed["providers"] = json!({(requested):safe_copy(exact)});
        }
        return (seed, empty);
    }
    (json!({}), empty)
}

pub fn launch_model_seed(source: &Value, expand: impl Fn(&str) -> String) -> Value {
    select(source, &expand, false).0
}

pub fn prepare_inherited_endpoint_seed(
    source: &Value,
    expand: impl Fn(&str) -> String,
) -> (Value, Aliases) {
    select(source, &expand, true)
}

pub fn merge_endpoint_seed(
    dst: &Value,
    seed: &Value,
    claimed: Option<&Aliases>,
    expand: impl Fn(&str) -> String,
) -> Value {
    if !dst.is_object() {
        return dst.clone();
    }
    let derived;
    let claimed = match claimed {
        Some(set) => set,
        None => {
            derived = select(seed, &expand, false).1;
            &derived
        }
    };
    let keep = |row: &Value, key: &str| {
        claimed.is_empty() || claimed.is_disjoint(&aliases(&expanded(row, &expand, false), key))
    };
    let mut merged = dst.clone();
    if dst["providers"].is_object() || seed["providers"].is_object() {
        let mut keyed = safe_copy(&seed["providers"])
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (k, row) in dst["providers"].as_object().into_iter().flatten() {
            if !keyed.contains_key(k) && keep(row, k) {
                keyed.insert(k.clone(), row.clone());
            }
        }
        merged["providers"] = Value::Object(keyed);
    }
    if dst["custom_providers"].is_array() || seed["custom_providers"].is_array() {
        let mut list = safe_copy(&seed["custom_providers"])
            .as_array()
            .cloned()
            .unwrap_or_default();
        list.extend(
            dst["custom_providers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| keep(row, ""))
                .cloned(),
        );
        merged["custom_providers"] = Value::Array(list);
    }
    merged
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        provider,
    }
    Cfg {
        providers,
        custom_providers,
    }
    SourceCfg {
        model,
        providers,
    }
    DstCfg {
        providers,
        custom_providers,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        name,
    }
}

crate::native::inputs::required! {
    Seed {
        custom_providers,
        providers,
    }
    SourceCfg {
        custom_providers,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Seed {
        custom_providers ["custom_providers"],
        providers ["providers"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        custom_providers,
        providers,
    }
    DstCfg {
        custom_providers,
        providers,
    }
    Entry {
        provider_key || "",
    }
    ModelCfg {
        provider,
    }
    Seed {
        custom_providers || [],
        model,
        providers || {},
    }
    SourceCfg {
        model,
        providers,
    }
}

crate::native::inputs::assign! {
    Merged {
        set_custom_providers ["custom_providers"],
        set_providers ["providers"],
    }
    Seed {
        set_custom_providers ["custom_providers"],
        set_providers ["providers"],
    }
    View {
        set_custom_providers ["custom_providers"],
        set_providers ["providers"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_are_frozen_without_resolving_credentials() {
        let source = json!({"model":{"provider":"custom:blue","api_key":"omit"},
            "providers":{"blue":{"name":"$NAME","base_url":"https://example.org","api_key":"omit"},
                "unused":{"url":"https://unused.example"}}});
        let (seed, names) = prepare_inherited_endpoint_seed(&source, |s| {
            assert_ne!(s, "omit");
            s.replace("$NAME", "My Endpoint")
        });
        assert_eq!(seed["providers"]["blue"]["name"], "My Endpoint");
        assert!(seed["providers"]["unused"].is_null());
        assert!(seed["model"]["api_key"].is_null());
        assert!(seed["providers"]["blue"]["api_key"].is_null());
        let dst = json!({"providers":{"other":{"name":"my-endpoint","enabled":false}},
            "custom_providers":[{"name":"BLUE"},{"name":"unrelated"}]});
        let merged = merge_endpoint_seed(&dst, &seed, Some(&names), str::to_owned);
        assert!(merged["providers"]["other"].is_null());
        assert_eq!(merged["custom_providers"], json!([{"name":"unrelated"}]));
    }

    #[test]
    fn tuning_does_not_claim_custom_identities() {
        let cfg = json!({"model":{"provider":"custom"},"providers":{"custom":{"timeout":2}}});
        let (seed, names) = prepare_inherited_endpoint_seed(&cfg, str::to_owned);
        assert!(names.is_empty());
        assert_eq!(seed["providers"]["custom"]["timeout"], 2);
    }
}
