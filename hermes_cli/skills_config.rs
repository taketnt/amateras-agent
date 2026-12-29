//! Global and platform-specific skill selections for the current profile.
use crate::gateway::platform_registry::SUPPORTED;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub type Names = BTreeSet<String>;

pub fn platforms() -> impl Iterator<Item = &'static str> {
    SUPPORTED.into_iter().filter(|s| *s != "api_server")
}

pub fn normalize_skill_names(v: &Value) -> Names {
    let entries = v
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(v));
    entries
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

pub fn get_disabled_skills(config: &Value, platform: Option<&str>, essential: &Names) -> Names {
    let skills = &config["skills"];
    let mut result = normalize_skill_names(&skills["disabled"]);
    if let Some(p) = platform.filter(|p| platforms().any(|name| name == *p)) {
        result.extend(normalize_skill_names(&skills["platform_disabled"][p]));
    }
    result.retain(|s| !essential.contains(s));
    result
}

pub fn save_disabled_skills(
    config: &mut Value,
    disabled: &Names,
    platform: Option<&str>,
    essential: &Names,
) -> Result<(), &'static str> {
    if !config.is_object() || (!config["skills"].is_null() && !config["skills"].is_object()) {
        return Err("invalid skills configuration");
    }
    let selected: Vec<_> = disabled.difference(essential).collect();
    if let Some(p) = platform {
        if !platforms().any(|name| name == p) {
            return Err("unsupported platform");
        }
        let old = &config["skills"]["platform_disabled"];
        if !old.is_null() && !old.is_object() {
            return Err("invalid platform configuration");
        }
        config["skills"]["platform_disabled"][p] = json!(selected);
    } else {
        config["skills"]["disabled"] = json!(selected);
    }
    Ok(())
}

pub fn selected_disabled(
    previous: &Names,
    visible: &[(String, String)],
    chosen: &Names,
    by_category: bool,
) -> Names {
    let mut disabled = previous.clone();
    for (name, category) in visible {
        let key = if by_category {
            if category.is_empty() {
                "uncategorized"
            } else {
                category.as_str()
            }
        } else {
            name.as_str()
        };
        if chosen.contains(key) {
            disabled.remove(name);
        } else {
            disabled.insert(name.clone());
        }
    }
    disabled
}

/// Extract only the local disabled lists. A YAML subset is read-only; never
/// serialize that partial projection over a user's full configuration.
pub fn read_selection(text: &str) -> Result<Value, &'static str> {
    let text = text.trim_start_matches('\u{feff}');
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        return v
            .is_object()
            .then_some(v)
            .ok_or("expected a configuration mapping");
    }
    let mut output = json!({});
    let mut inside = false;
    let mut in_platforms = false;
    let mut list: Option<String> = None;
    let mut depth = 0;
    for line in text.lines() {
        let value = line.trim();
        if value.is_empty() || value.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 {
            inside = value.starts_with("skills:");
            depth = 0;
            list = None;
            in_platforms = false;
            if inside
                && !matches!(value[7..].trim(), "" | "{}")
                && !value[7..].trim().starts_with('#')
            {
                return Err("unsupported inline skills mapping");
            }
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(item) = value.strip_prefix("- ") {
            if let Some(key) = &list {
                let slot = if key == "disabled" {
                    &mut output["skills"]["disabled"]
                } else {
                    &mut output["skills"]["platform_disabled"][key.as_str()]
                };
                let s = item
                    .split(" #")
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .trim_matches(['\'', '"']);
                slot.as_array_mut()
                    .ok_or("invalid skill list")?
                    .push(json!(s));
            }
            continue;
        }
        if depth == 0 {
            depth = indent;
        }
        let Some((key, rest)) = value.split_once(':') else {
            return Err("invalid skills configuration");
        };
        list = None;
        if indent == depth {
            in_platforms = key == "platform_disabled";
            if key != "disabled" {
                continue;
            }
        } else if !in_platforms || !platforms().any(|p| p == key) {
            continue;
        }
        let raw = rest.split(" #").next().unwrap_or_default().trim();
        let parsed = if raw.is_empty() || raw == "null" || raw.starts_with('#') {
            json!([])
        } else if raw.starts_with('[') && raw.ends_with(']') {
            json!(raw[1..raw.len() - 1]
                .split(',')
                .map(|s| s.trim().trim_matches(['\'', '"']))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>())
        } else if raw.starts_with(['&', '*', '[', '{', '|', '>']) {
            return Err("unsupported skill list");
        } else {
            json!([raw.trim_matches(['\'', '"'])])
        };
        if key == "disabled" {
            output["skills"]["disabled"] = parsed;
        } else {
            output["skills"]["platform_disabled"][key] = parsed;
        }
        list = Some(key.into());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_keeps_essential_and_hidden_entries() {
        let mut cfg = read_selection(
            "skills:\n  disabled: [a, core]\n  platform_disabled:\n    slack:\n      - b\n",
        )
        .unwrap();
        let essential = Names::from(["core".into()]);
        let old = get_disabled_skills(&cfg, Some("slack"), &essential);
        assert_eq!(old, Names::from(["a".into(), "b".into()]));
        let chosen = selected_disabled(
            &old,
            &[("a".into(), "docs".into())],
            &Names::from(["docs".into()]),
            true,
        );
        assert_eq!(chosen, Names::from(["b".into()]));
        assert!(save_disabled_skills(&mut cfg, &chosen, Some("api_server"), &essential).is_err());
    }
}
