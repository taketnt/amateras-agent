//! Offline Codex picker. The caller supplies model metadata, never account tokens.
use super::model_retirement::model_retirement;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_CODEX_MODELS: &[&str] = &[
    "gpt-6-sol",
    "gpt-6-luna",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
];
pub const CODEX_CONTEXT_VARIANT_SUFFIX: &str = "-900k";

fn slug(raw: &str) -> &str {
    raw.trim().rsplit('/').next().unwrap_or("")
}

pub fn codex_model_requires_account_discovery(model: &str) -> bool {
    let id = slug(model).to_ascii_lowercase();
    let id = id
        .split_once(':')
        .filter(|(p, _)| matches!(*p, "openai-codex" | "openai" | "chatgpt" | "chatgpt-codex"))
        .map_or(id.as_str(), |(_, name)| name);
    matches!(
        id.strip_suffix(CODEX_CONTEXT_VARIANT_SUFFIX).unwrap_or(id),
        "gpt-6-astra" | "gpt-6.2-astra" | "gpt-6.2-sol" | "gpt-6.3-astra"
    )
}

fn allowlisted(slug: &str) -> bool {
    matches!(
        slug,
        "gpt-5.4"
            | "gpt-daybreak-blue-latest"
            | "gpt-6-astra"
            | "gpt-6.1-sol"
            | "gpt-6.1-terra"
            | "gpt-6.2-sol"
            | "gpt-6.2-astra"
            | "gpt-6.3-astra"
    ) || DEFAULT_CODEX_MODELS.iter().any(|base| {
        slug == *base
            || slug
                .strip_prefix(*base)
                .and_then(|s| s.strip_prefix('-'))
                .is_some_and(|date| {
                    date.len() == 10
                        && date.bytes().enumerate().all(|(i, c)| {
                            if matches!(i, 4 | 7) {
                                c == b'-'
                            } else {
                                c.is_ascii_digit()
                            }
                        })
                })
    })
}

pub fn codex_extended_window(model: &str, ctx: Option<i64>, max: Option<i64>) -> Option<i64> {
    if let (Some(n), Some(m)) = (ctx.filter(|n| *n > 0), max.filter(|m| *m > 0)) {
        let cap = m.min(900_000);
        return (cap > n).then_some(cap);
    }
    (allowlisted(&slug(model).to_ascii_lowercase())
        && ctx.is_none_or(|n| (272_000..900_000).contains(&n)))
    .then_some(900_000)
}

pub fn ranked_slugs(entries: &Value) -> Vec<String> {
    let mut ranked = Vec::new();
    for e in entries.as_array().into_iter().flatten() {
        let id = e["slug"].as_str().unwrap_or("").trim();
        let visibility = e["visibility"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if id.is_empty()
            || id.chars().any(char::is_control)
            || matches!(visibility.as_str(), "hide" | "hidden")
        {
            continue;
        }
        let priority = e["priority"].as_f64().map_or(10000, |n| n as i64);
        ranked.push((priority, id));
    }
    ranked.sort_unstable();
    let mut seen = BTreeSet::new();
    ranked
        .into_iter()
        .filter(|&(_, id)| seen.insert(id))
        .map(|(_, id)| id.to_owned())
        .collect()
}

pub fn finalize_codex_models(ids: &[String], entries: &Value) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut ordered: Vec<String> = ids
        .iter()
        .filter(|s| seen.insert((*s).clone()))
        .cloned()
        .collect();
    for (new, old) in [("gpt-6-sol", "gpt-5.6-sol"), ("gpt-6-luna", "gpt-5.6-luna")] {
        if seen.contains(old) && seen.insert(new.into()) {
            ordered.push(new.into());
        }
    }
    let mut windows = BTreeMap::new();
    for e in entries.as_array().into_iter().flatten() {
        if let Some(id) = e["slug"].as_str() {
            windows.insert(
                id.trim(),
                (
                    e["context_window"].as_i64(),
                    e["max_context_window"].as_i64(),
                ),
            );
        }
    }
    let mut result = Vec::new();
    for id in ordered {
        let (ctx, max) = windows.get(id.as_str()).copied().unwrap_or_default();
        let variant = format!("{id}{CODEX_CONTEXT_VARIANT_SUFFIX}");
        let add = !id.ends_with(CODEX_CONTEXT_VARIANT_SUFFIX)
            && !seen.contains(&variant)
            && codex_extended_window(&id, ctx, max).is_some();
        result.push(id);
        if add {
            result.push(variant);
        }
    }
    result
}

/// Only supply an authoritative list when already present in this account's local session.
pub fn get_codex_model_ids(
    default: Option<&str>,
    cache: &Value,
    account_entries: Option<&Value>,
) -> Vec<String> {
    if let Some(entries) = account_entries {
        let ids = ranked_slugs(entries);
        if !ids.is_empty() {
            return finalize_codex_models(&ids, entries);
        }
    }
    let hints = default
        .into_iter()
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
        .map(str::to_owned)
        .chain(ranked_slugs(&cache["models"]))
        .chain(DEFAULT_CODEX_MODELS.iter().map(|v| v.to_string()))
        .filter(|id| {
            !codex_model_requires_account_discovery(id)
                && model_retirement("openai-codex", id).is_none()
        })
        .collect::<Vec<_>>();
    finalize_codex_models(&hints, &Value::Null)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("CODEX_HOME", InputType::Text, None)]
};

crate::native::inputs::fields! {
    Payload {
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        context_window,
        max_context_window,
        priority,
        slug,
        visibility,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        models,
    }
}

crate::native::inputs::required! {
    Item {
        slug,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn offline_filters_retired_hidden_and_account_only() {
        let cache = json!({"models":[{"slug":"gpt-5.5"},{"slug":"gpt-6.2-sol"},{"slug":"x","visibility":"hide"}]});
        let ids = get_codex_model_ids(Some("openai/gpt-6-astra-900k"), &cache, None);
        assert_eq!(ids.len(), 10);
        assert_eq!(ids[0], "gpt-6-sol");
        assert_eq!(ids[1], "gpt-6-sol-900k");
    }

    #[test]
    fn catalog_window_precedence_and_forward_compatibility() {
        let entries = json!([{"slug":"gpt-5.6-sol","priority":1,"context_window":400000,"max_context_window":400000},
            {"slug":"x","priority":0,"context_window":32000,"max_context_window":200000}]);
        assert_eq!(
            get_codex_model_ids(None, &Value::Null, Some(&entries)),
            ["x", "x-900k", "gpt-5.6-sol", "gpt-6-sol", "gpt-6-sol-900k"]
        );
        assert_eq!(codex_extended_window("gpt-6-sol-pro", None, None), None);
        assert_eq!(
            codex_extended_window("gpt-6-sol-2026-10-04", None, None),
            Some(900000)
        );
    }
}
