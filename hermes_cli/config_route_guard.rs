//! Guard local provider changes before committing a configuration document.
use super::{
    config_env_refs::{expand_env_vars, EnvRefs},
    route_identity::normalize_route_base_url,
};
use crate::{providers::ADOPTED_PROVIDERS, utils::urls::same_base_url_origin};
use serde_json::Value;

const FIELDS: &[&str] = &["api_key", "api", "key_env", "api_key_env", "api_mode"];

fn route(provider: &str, url: &str) -> (String, String) {
    let provider = provider.trim().to_ascii_lowercase();
    let provider = if provider == "auto" {
        String::new()
    } else {
        provider
    };
    (provider, normalize_route_base_url(url.trim()))
}

fn current(block: &Value) -> (String, String) {
    route(
        block["provider"].as_str().unwrap_or(""),
        block["base_url"].as_str().unwrap_or(""),
    )
}

fn custom_origin(old: &str, provider: &str, url: &str) -> bool {
    provider == "custom" && !old.is_empty() && !url.is_empty() && same_base_url_origin(old, url)
}

pub fn clear_aux_credentials_on_route_change(entry: &mut Value, provider: &str, url: &str) -> bool {
    let old = current(entry);
    let new = route(provider, url);
    if old == new || custom_origin(&old.1, &new.0, &new.1) {
        return false;
    }
    let Some(map) = entry.as_object_mut() else {
        return false;
    };
    for &key in FIELDS {
        map.remove(key);
    }
    true
}

pub fn drop_carried_route_state(
    old: &Value,
    new: &mut Value,
    config: &Value,
    env: &EnvRefs<'_>,
    owns: impl Fn(&str, &str, &Value) -> Option<bool>,
) {
    if !old.is_object() || !new.is_object() || current(old) == current(new) {
        return;
    }
    let (prior, endpoint) = current(old);
    let (provider, _) = current(new);
    let url = new["base_url"]
        .as_str()
        .unwrap_or("")
        .trim()
        .trim_end_matches('/');
    let carried = !url.is_empty() && normalize_route_base_url(url) == endpoint;
    let remove_url = carried
        && provider != prior
        && (!ADOPTED_PROVIDERS.contains(&provider.as_str())
            || owns(&provider, url, config) != Some(true));
    if !remove_url && (carried || custom_origin(&endpoint, &provider, url)) {
        return;
    }
    let Some(map) = new.as_object_mut() else {
        return;
    };
    if remove_url {
        map.remove("base_url");
    }
    let fields = if prior.is_empty() && endpoint.is_empty() {
        &FIELDS[2..]
    } else {
        FIELDS
    };
    for &key in fields {
        if map
            .get(key)
            .is_some_and(|v| v == &old[key] || *v == expand_env_vars(&old[key], env))
        {
            map.remove(key);
        }
    }
}

fn path(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut piece = String::new();
    let mut chars = raw.trim().chars();
    while let Some(c) = chars.next() {
        match c {
            '.' => parts.push(std::mem::take(&mut piece)),
            '\\' => piece.push(chars.next().unwrap_or('\\')),
            _ => piece.push(c),
        }
    }
    parts.push(piece);
    parts
}

/// The ownership check uses local provider metadata only. Unknown endpoints are
/// removed on reassignment. Diagnostics never echo credentials or URL values.
pub fn stale_route_notice(
    config: &mut Value,
    dotted_key: &str,
    value: &str,
    owns: impl Fn(&str, &str, &Value) -> Option<bool>,
) -> String {
    let parts = path(dotted_key);
    let task = match parts.as_slice() {
        [a, b] if a.eq_ignore_ascii_case("model") && b.eq_ignore_ascii_case("provider") => None,
        [a, t, b] if a.eq_ignore_ascii_case("auxiliary") && b.eq_ignore_ascii_case("provider") => {
            Some(t.as_str())
        }
        _ => return String::new(),
    };
    let block = match task {
        Some(t) => &config["auxiliary"][t],
        None => &config["model"],
    };
    let old = block["provider"].as_str().unwrap_or("").trim();
    if !block.is_object() || old.eq_ignore_ascii_case(value.trim()) {
        return String::new();
    }
    let provider = value.trim().to_ascii_lowercase();
    let url = block["base_url"].as_str().unwrap_or("").trim();
    if !url.is_empty()
        && ADOPTED_PROVIDERS.contains(&provider.as_str())
        && owns(&provider, url, config) == Some(true)
    {
        return String::new();
    }
    let unassigned = old.is_empty() || old.eq_ignore_ascii_case("auto");
    let block = match task {
        Some(t) => &mut config["auxiliary"][t],
        None => &mut config["model"],
    };
    let Some(map) = block.as_object_mut() else {
        return String::new();
    };
    let mut cleared = Vec::new();
    for key in ["base_url", "api_mode"] {
        if map.get(key).is_some_and(|v| !v.is_null() && v != "") {
            map.remove(key);
            cleared.push(key);
        }
    }
    let retain_inline = unassigned && cleared.is_empty();
    for &key in &FIELDS[..4] {
        if retain_inline && matches!(key, "api_key" | "api") {
            continue;
        }
        if map.remove(key).is_some() {
            cleared.push(key);
        }
    }
    if cleared.is_empty() {
        return String::new();
    }
    format!(
        "  Cleared {} on provider change. Set base_url again for a custom endpoint.",
        cleared.join(", ")
    )
}

crate::hermes_cli::config::readers! {
    UserConfig {
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        base_url,
        provider || "",
    }
    Entry {
        base_url,
        provider,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    New {
        base_url,
        provider,
    }
    Old {
        base_url,
        provider,
    }
    UserConfig {
        model,
    }
}

crate::native::inputs::edits! {
    New {
        pop_base_url remove ["base_url"],
    }
}

crate::native::inputs::normalized! {
    Block {
        provider_strip ["provider"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn route_switch_strips_expanded_key_but_respects_new_values() {
        let old = json!({"provider":"custom","base_url":"https://a.invalid","api_key":"$\x7bKEY}","api_mode":"old"});
        let mut new = json!({"provider":"anthropic","base_url":"https://a.invalid/","api_key":"test","api_mode":"new"});
        let vars = [("KEY".to_owned(), "test".to_owned())]
            .into_iter()
            .collect();
        drop_carried_route_state(
            &old,
            &mut new,
            &Value::Null,
            &EnvRefs::refs_read_from(&vars),
            |_, _, _| None,
        );
        assert_eq!(new, json!({"provider":"anthropic","api_mode":"new"}));
    }

    #[test]
    fn escaped_task_name_and_unassigned_key() {
        let mut cfg = json!({"auxiliary":{"a.b":{"api_key":"keep","key_env":"drop"}}});
        let notice =
            stale_route_notice(&mut cfg, r"auxiliary.a\.b.provider", "custom", |_, _, _| {
                None
            });
        assert!(!notice.contains("keep"));
        assert_eq!(cfg["auxiliary"]["a.b"], json!({"api_key":"keep"}));
    }
}
