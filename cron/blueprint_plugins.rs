//! Validate automation blueprints explicitly provided by installed plugins.
use super::blueprint_catalog::{fill_blueprint, render, AutomationBlueprint};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn valid_slot(s: &str) -> bool {
    s.chars().count() <= 64
        && s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}
fn valid_key(s: &str, plugin: bool) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes().all(|c| {
            c.is_ascii_digit()
                || c.is_ascii_lowercase()
                || matches!(c, b'-' | b'_')
                || plugin && (c.is_ascii_uppercase() || c == b'.')
        })
}
fn required<'a>(obj: &'a Value, key: &str) -> Result<&'a str, String> {
    obj[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} must be a non-empty string"))
}

pub fn build_plugin_blueprint(
    plugin: &str,
    key: &str,
    raw: &Value,
    validate_schedule: impl FnOnce(&str) -> Result<(), String>,
) -> Result<AutomationBlueprint, String> {
    if !valid_key(plugin, true) || !valid_key(key, false) {
        return Err("invalid blueprint namespace or key".into());
    }
    let mut bp = json!({"key":format!("{plugin}:{key}"),"plugin":plugin,"category":"general","deliver_default":"origin","slots":[],"skills":[],"tags":[]});
    for field in [
        "title",
        "description",
        "schedule_template",
        "prompt_template",
        "category",
        "deliver_default",
    ] {
        if raw.get(field).is_some() || bp.get(field).is_none() {
            bp[field] = required(raw, field)?.into()
        }
    }
    for field in ["skills", "tags"] {
        if let Some(list) = raw.get(field) {
            if !list.as_array().is_some_and(|v| {
                v.iter()
                    .all(|s| s.as_str().is_some_and(|s| !s.trim().is_empty()))
            }) {
                return Err(format!("{field} must be a list of non-empty strings"));
            }
            bp[field] = list.clone();
        }
    }
    let mut names = BTreeSet::new();
    let mut slots = Vec::new();
    if let Some(fields) = raw.get("slots") {
        for slot in fields.as_array().ok_or("slots must be a list")? {
            let mut item = json!({"name":null,"type":null,"label":null,"help":"","default":null,"strict":true,"optional":false,"options":[]});
            for (k, v) in slot.as_object().ok_or("slot must be a mapping")? {
                if item.get(k).is_none() {
                    return Err(format!("unknown slot field {k}"));
                }
                item[k.as_str()] = v.clone();
            }
            let name = item["name"].as_str().ok_or("missing slot name")?;
            if !valid_slot(name) || !names.insert(name.to_owned()) {
                return Err(format!("invalid or duplicate slot {name}"));
            }
            required(&item, "label")?;
            if !matches!(
                item["type"].as_str(),
                Some("enum" | "text" | "time" | "weekdays")
            ) {
                return Err("unknown slot type".into());
            }
            if item["options"].is_null() {
                item["options"] = json!([])
            }
            if !item["options"].is_array()
                || !item["strict"].is_boolean()
                || !item["optional"].is_boolean()
            {
                return Err("invalid slot options".into());
            }
            slots.push(item);
        }
    }
    for field in ["prompt_template", "schedule_template"] {
        render(required(&bp, field)?, |name| {
            if !valid_slot(name) {
                return Err(format!("invalid placeholder {name}"));
            }
            let needed = match (field, name) {
                ("schedule_template", "hour" | "minute") => "time",
                ("schedule_template", "dow") => return Ok(String::new()),
                _ => name,
            };
            let slot = slots
                .iter()
                .find(|s| s["name"] == needed)
                .ok_or_else(|| format!("unknown placeholder {name}"))?;
            if field == "prompt_template"
                && slot["optional"] == true
                && (slot["default"].is_null() || slot["default"] == "")
            {
                return Err(format!("optional slot {name} needs a default"));
            }
            Ok(String::new())
        })?;
    }
    let can_fill = slots
        .iter()
        .all(|s| s["optional"] == true || (!s["default"].is_null() && s["default"] != ""));
    bp["slots"] = Value::Array(slots);
    if can_fill {
        let spec = fill_blueprint(&bp, &json!({}), None)?;
        validate_schedule(spec["schedule"].as_str().ok_or("invalid schedule")?)?;
    }
    Ok(bp)
}
pub fn plugin_blueprints<E>(
    registered: Result<Vec<AutomationBlueprint>, E>,
) -> Vec<AutomationBlueprint> {
    registered.unwrap_or_default()
}

crate::native::patterns::compiled!(KEY_PATTERN, r#"^[a-z0-9][a-z0-9_-]{0,63}$"#);

crate::native::patterns::compiled!(NAMESPACE_PATTERN, r#"^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$"#);

crate::native::patterns::compiled!(SLOT_NAME_PATTERN, r#"^[A-Za-z_]\w{0,63}$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        name,
    }
}

crate::native::inputs::required! {
    Data {
        options,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        options ["options"],
    }
}

crate::native::inputs::assign! {
    Data {
        set_options ["options"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_derived_slot_dependencies() {
        let mut b = json!({"title":"A","description":"B","schedule_template":"{minute} {hour} * * *","prompt_template":"{{literal}} {{x}}","slots":[]});
        assert!(build_plugin_blueprint("my.plugin", "key", &b, |_| Ok(())).is_err());
        b["slots"] = json!([{"name":"time","type":"time","label":"When","default":"8:05"}]);
        let bp = build_plugin_blueprint("my.plugin", "key", &b, |s| {
            assert_eq!(s, "5 8 * * *");
            Ok(())
        })
        .unwrap();
        assert_eq!(bp["key"], "my.plugin:key");
        b["prompt_template"] = "{time.attr}".into();
        assert!(build_plugin_blueprint("p", "k", &b, |_| Ok(())).is_err());
    }
}
