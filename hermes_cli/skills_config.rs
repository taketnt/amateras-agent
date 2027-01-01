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

/// Keep the complete mapping so a subsequent selection edit preserves siblings.
pub fn read_selection(text: &str) -> Result<Value, &'static str> {
    super::config_backend::parse(text).map_err(|_| "invalid profile configuration")
}

crate::hermes_cli::config::readers! {
    Config {
        skills,
    }
    SkillsCfg {
        disabled,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        skills || {},
    }
}

crate::native::inputs::required! {
    Config {
        skills,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    SkillsCfg {
        disabled,
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_skills insert ["skills"] => {},
    }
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
