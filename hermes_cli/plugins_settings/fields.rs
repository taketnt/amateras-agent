//! Project a decoded plugin schema without returning secret values.
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub fn relative_key(key: &str) -> bool {
    let root = key
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    !matches!(root.as_str(), "model" | "plugins" | "security" | "settings")
        && key.split('.').all(|part| {
            (1..=128).contains(&part.len())
                && part.as_bytes()[0].is_ascii_alphanumeric()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
}

pub fn secret_env_name(id: &str, key: &str, spec: &Value) -> String {
    if let Some(env) = spec["env"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return env.to_owned();
    }
    format!("{id}_{key}")
        .to_uppercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

fn choices(spec: &Value) -> Vec<String> {
    spec.get("choices")
        .unwrap_or(&spec["enum"])
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string())
        })
        .collect()
}

pub fn field_type(spec: &Value) -> &'static str {
    if spec["secret"] == true {
        return "secret";
    }
    match spec["type"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "secret" => "secret",
        "number" | "float" | "integer" | "int" => "number",
        "bool" | "boolean" => "boolean",
        "list" | "array" | "dict" | "object" => "json",
        _ if !choices(spec).is_empty() => "enum",
        _ => "string",
    }
}

pub fn portable_secret_env(
    id: &str,
    schema: &Map<String, Value>,
    allowed: impl Fn(&str) -> bool,
) -> BTreeMap<String, bool> {
    let mut names = BTreeMap::new();
    for (key, spec) in schema {
        if field_type(spec) == "secret" {
            let name = secret_env_name(id, key, spec);
            if !name.is_empty() && allowed(&name.to_ascii_uppercase()) {
                *names.entry(name).or_insert(false) |= spec["required"] == true;
            }
        }
    }
    names
}

pub fn plugin_settings_fields(
    id: &str,
    schema: &Map<String, Value>,
    current: &Value,
    secret_present: impl Fn(&str) -> bool,
) -> Vec<Value> {
    let mut fields = Vec::new();
    for (key, spec) in schema {
        if !spec.is_object() || !relative_key(key) {
            continue;
        }
        let kind = field_type(spec);
        let label = ["label", "title"]
            .iter()
            .filter_map(|&k| spec[k].as_str())
            .find(|s| !s.is_empty())
            .unwrap_or(key);
        let mut field = json!({
            "key": key, "label": label, "type": kind, "required": spec["required"] == true,
            "description": spec["description"].as_str().unwrap_or("")
        });
        if kind == "secret" {
            let env = secret_env_name(id, key, spec);
            field["has_value"] = json!(secret_present(&env));
            field["env"] = Value::String(env);
        } else {
            if kind == "enum" {
                field["choices"] = json!(choices(spec));
            }
            if let Some(default) = spec.get("default") {
                field["default"] = default.clone();
            }
            field["value"] = current
                .get(key.as_str())
                .or_else(|| {
                    crate::hermes_cli::plugins_state::nested_plugin_value(
                        current,
                        &key.split('.').collect::<Vec<_>>(),
                    )
                })
                .unwrap_or(&spec["default"])
                .clone();
        }
        fields.push(field);
    }
    fields
}

/// Validate the entire request before forwarding any changes to the local store.
pub fn save_plugin_settings(
    schema: &Map<String, Value>,
    values: &Map<String, Value>,
    mut save: impl FnMut(&[&str], &Value) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    for (key, value) in values {
        let spec = schema
            .get(key)
            .filter(|s| s.is_object() && relative_key(key))
            .ok_or_else(|| format!("undeclared or invalid setting {key}"))?;
        let kind = field_type(spec);
        let valid = match kind {
            "secret" => return Err(format!("{key} belongs in .env")),
            "number" => value.is_number(),
            "boolean" => value.is_boolean(),
            "json" => value.is_array() || value.is_object(),
            "enum" => value
                .as_str()
                .is_some_and(|v| choices(spec).iter().any(|c| c == v)),
            _ => value.is_string(),
        };
        if !valid {
            return Err(format!("{key} should be {kind}"));
        }
    }
    for (key, value) in values {
        save(&key.split('.').collect::<Vec<_>>(), value)?;
    }
    Ok(values.keys().cloned().collect())
}

pub fn lookup_field_types(key: &str) -> Option<&'static str> {
    match key {
        "str" | "string" => Some("string"),
        "int" | "integer" | "float" | "number" => Some("number"),
        "bool" | "boolean" => Some("boolean"),
        "list" | "array" | "dict" | "object" => Some("json"),
        "secret" => Some("secret"),
        _ => None,
    }
}

crate::native::patterns::compiled!(ENV_NAME_CLEAN_PATTERN, r#"[^A-Z0-9]+"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        config_schema,
    }
    Entry {
        settings,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Spec {
        default_field ["default"],
        description || "",
        enum_field ["enum"],
        env || "",
        label,
        required,
        title,
        type_field ["type"] || "str",
    }
}

crate::native::inputs::required! {
    Spec {
        default_field ["default"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Spec {
        default_field ["default"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Spec {
        label_or_title ["label", "title"],
    }
}

crate::native::inputs::assign! {
    Field {
        set_choices ["choices"],
        set_default ["default"],
        set_value ["value"],
    }
}

crate::native::inputs::checks! {
    Spec {
        required_is_true ["required"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Spec {
        env_strip ["env"] trim true true => "",
        type_field_lower ["type"] lower true true => "str",
    }
}

/// Plan all relative keys together. The configuration store resolves dotted
/// aliases, so refuse a shadowing literal before submitting the batch.
pub fn settings_patch(
    doc: &Value,
    id: &str,
    schema: &Map<String, Value>,
    values: &Map<String, Value>,
) -> Result<(crate::hermes_cli::config_store::ConfigPatch, Vec<String>), String> {
    use crate::hermes_cli::{
        config::step, config_store::ConfigPatch, plugins_state::save_plugin_setting,
    };
    let mut patch = ConfigPatch::default();
    let written = save_plugin_settings(schema, values, |segments, value| {
        let key = segments.join(".");
        save_plugin_setting(
            id,
            &key,
            value.clone(),
            false,
            |_| false,
            |parts, _| {
                let path = parts.iter().map(|s| s.to_string()).collect::<Vec<_>>();
                let mut node = doc;
                for i in 0..path.len() {
                    if step(node, &path[i..]).1 != 1 || !node.is_object() {
                        return Err(std::io::ErrorKind::InvalidInput.into());
                    }
                    let Some(next) = node.get(&path[i]) else {
                        break;
                    };
                    node = next;
                }
                let escaped = parts
                    .iter()
                    .map(|p| p.replace('.', r"\."))
                    .collect::<Vec<_>>()
                    .join(".");
                patch.set.insert(escaped, value.clone());
                Ok(())
            },
        )
        .map_err(|_| "invalid plugin path".to_owned())
    })?;
    patch.apply(doc, &[])?;
    Ok((patch, written))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_never_enter_config_or_projection() {
        let schema = json!({"a":{"type":"int"}, "z":{"secret":true,"default":"hidden"}});
        let schema = schema.as_object().unwrap();
        let values = json!({"a":1, "z":"hidden"});
        let fields = plugin_settings_fields("t-x", schema, &values, |k| k == "T_X_Z");
        assert!(!json!(fields).to_string().contains("hidden"));
        assert!(
            save_plugin_settings(schema, values.as_object().unwrap(), |_, _| panic!()).is_err()
        );
        assert!(!relative_key("SECURITY.key"));
        assert!(!relative_key("a..b"));
    }
}
