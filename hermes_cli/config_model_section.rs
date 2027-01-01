//! Canonical model configuration for loading and saving. No provider lookup.
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

fn provider_id(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.trim().to_owned(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        _ => value.to_string(),
    }
}

fn nonempty(value: &Value) -> String {
    if truthy(value) {
        provider_id(value)
    } else {
        String::new()
    }
}

pub fn normalize_root_model_keys(config: &Value) -> Value {
    normalize_with_warnings(config, &mut BTreeSet::new(), |_| {})
}

/// Keep the warning set in the caller's profile. Only paths are reported,
/// never nested values, and ignored fields cannot influence routing.
pub fn normalize_with_warnings(
    config: &Value,
    warned: &mut BTreeSet<String>,
    mut warn: impl FnMut(&str),
) -> Value {
    let Some(root) = config.as_object() else {
        return config.clone();
    };
    let input = &config["model"];
    let ids = ["default", "model", "name"];
    let needs_work = (!input["provider"].is_null() && !input["provider"].is_string())
        || ["api_base", "model", "name"]
            .iter()
            .any(|key| truthy(&input[*key]))
        || ids.iter().any(|key| input[*key].is_object());
    let legacy = ["provider", "base_url", "context_length", "api_base"]
        .iter()
        .any(|key| truthy(&config[*key]));
    if !legacy && !needs_work {
        return config.clone();
    }

    let mut result = root.clone();
    let mut model = if input.is_object() {
        input.clone()
    } else if truthy(input) {
        json!({"default":input})
    } else {
        json!({})
    };
    for key in ids {
        if !model[key].is_object() {
            continue;
        }
        let nested = model[key].take();
        let id = if truthy(&nested["model"]) {
            &nested["model"]
        } else {
            &nested["default"]
        };
        model[key] = Value::String(nonempty(id));
        let provider = nonempty(&nested["provider"]);
        let outer = nonempty(&model["provider"]);
        if !provider.is_empty() && (outer.is_empty() || outer == "auto") {
            model["provider"] = Value::String(provider);
        }
        if let Some(fields) = nested.as_object() {
            for extra in fields.keys() {
                if matches!(extra.as_str(), "model" | "default" | "provider") {
                    continue;
                }
                let path = format!("model.{key}.{extra}");
                if warned.insert(path.clone()) {
                    warn(&format!(
                        "Unsupported {path} discarded when normalizing the model ID"
                    ));
                }
            }
        }
    }

    for key in ["provider", "base_url", "context_length"] {
        if let Some(value) = result.remove(key) {
            if truthy(&value) && !truthy(&model[key]) {
                model[key] = value;
            }
        }
    }
    if !model["provider"].is_null() {
        model["provider"] = Value::String(provider_id(&model["provider"]));
    }
    let fields = model.as_object_mut().expect("model is a mapping");
    let aliases = [result.remove("api_base"), fields.remove("api_base")];
    if !fields.get("base_url").is_some_and(truthy) {
        if let Some(url) = aliases.into_iter().flatten().find(truthy) {
            fields.insert("base_url".into(), url);
        }
    }
    if !fields.get("default").is_some_and(truthy) {
        let alias = ["model", "name"]
            .into_iter()
            .filter_map(|key| fields.get(key))
            .find(|v| truthy(v))
            .cloned();
        if let Some(id) = alias {
            fields.insert("default".into(), id);
        }
    }
    if fields.get("default").is_some_and(truthy) {
        fields.remove("model");
        fields.remove("name");
    }
    result.insert("model".into(), model);
    Value::Object(result)
}

crate::hermes_cli::config::readers! {
    Config {
        model,
        api_base,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Model {
        api_base,
        base_url,
        default_field ["default"],
        model,
        name,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Model {
        model_or_name ["model", "name"],
    }
    ModelIn {
        model_or_name ["model", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        api_base,
        model,
    }
    ModelIn {
        api_base,
        model,
        name,
        provider,
    }
}

crate::native::inputs::edits! {
    Config {
        pop_api_base remove ["api_base"] => null,
    }
    Model {
        pop_api_base remove ["api_base"] => null,
        pop_model remove ["model"] => null,
        pop_name remove ["name"] => null,
    }
}

crate::native::inputs::assign! {
    Config {
        set_model ["model"],
    }
    Model {
        set_base_url ["base_url"],
        set_default ["default"],
        set_provider ["provider"],
    }
}

crate::native::inputs::checks! {
    Model {
        has_default ["default"] truthy,
        provider_is_not_null ["provider"] ne => null,
    }
    ModelIn {
        has_model ["model"] truthy,
    }
}

crate::native::inputs::normalized! {
    Model {
        provider_strip ["provider"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_values_win_and_normalization_is_idempotent() {
        let raw = json!({
            "model":{"default":"m","model":"x","name":"y","provider":" explicit ",
                     "api_base":"nested","context_length":100},
            "provider":"other","context_length":42,"api_base":"root","unrelated":true
        });
        let result = normalize_root_model_keys(&raw);
        assert_eq!(
            result,
            json!({
                "model":{"default":"m","provider":"explicit","context_length":100,"base_url":"root"},
                "unrelated":true
            })
        );
        assert_eq!(normalize_root_model_keys(&result), result);
        assert_eq!(raw["model"]["provider"], " explicit ");
    }

    #[test]
    fn nested_id_promotes_only_provider_and_model_and_warns_once() {
        let raw = json!({
            "model":{"provider":"auto","name":"fallback","model":{
                "model":" a ","default":"b","provider":"custom","base_url":"private"
            }}
        });
        let mut seen = BTreeSet::new();
        let mut warnings = Vec::new();
        for _ in 0..2 {
            let result = normalize_with_warnings(&raw, &mut seen, |m| warnings.push(m.to_owned()));
            assert_eq!(result, json!({"model":{"default":"a","provider":"custom"}}));
        }
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("model.model.base_url"));
        assert!(!warnings[0].contains("private"));
    }

    #[test]
    fn bare_ids_and_legacy_scalar_providers() {
        let raw = json!({"model":"m"});
        assert_eq!(normalize_root_model_keys(&raw), raw);
        let raw = json!({"model":"m","provider":2});
        assert_eq!(
            normalize_root_model_keys(&raw),
            json!({"model":{"default":"m","provider":"2"}})
        );
        assert_eq!(
            normalize_root_model_keys(&json!({"model":{"name":"m"}})),
            json!({"model":{"default":"m"}})
        );
    }
}
