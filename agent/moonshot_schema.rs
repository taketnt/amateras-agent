//! Repair only schema keywords. Never interpret examples, defaults, or user data as schemas.
use serde_json::{json, Value};
pub fn is_moonshot_model(model: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    let tail = model.rsplit('/').next().unwrap_or_default();
    model.starts_with("kimi")
        || model.contains("/kimi")
        || model.contains("moonshot")
        || tail == "k3"
        || tail.starts_with("k3.")
        || tail.starts_with("k3-")
}
fn required(node: &mut Value) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    let mut names = obj
        .remove("required")
        .and_then(|v| {
            if let Value::Array(a) = v {
                Some(a)
            } else {
                None
            }
        })
        .unwrap_or_default();
    if let Some(props) = obj.get("properties").and_then(Value::as_object) {
        names.retain(|n| n.as_str().is_some_and(|k| props.contains_key(k)))
    }
    obj.insert("required".into(), Value::Array(names));
}
fn repair(node: &mut Value) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    for (key, value) in obj.iter_mut() {
        match key.as_str() {
            "properties" | "patternProperties" | "$defs" | "definitions" => {
                if let Some(map) = value.as_object_mut() {
                    map.values_mut().for_each(repair)
                }
            }
            "anyOf" | "oneOf" | "allOf" | "prefixItems" => {
                if let Some(list) = value.as_array_mut() {
                    list.iter_mut().for_each(repair)
                }
            }
            "items"
            | "contains"
            | "not"
            | "additionalProperties"
            | "propertyNames"
            | "if"
            | "then"
            | "else" => repair(value),
            _ => {}
        }
    }
    if obj.get("anyOf").is_some_and(Value::is_array) {
        obj.remove("type");
        let mut branches = obj.remove("anyOf").unwrap_or_default();
        let a = branches.as_array_mut().expect("array");
        let concrete = a
            .iter()
            .filter(|v| v.is_object() && v["type"] != "null")
            .count();
        if concrete == 0 || concrete == a.len() {
            obj.insert("anyOf".into(), branches);
            return;
        }
        a.retain(|v| v.is_object() && v["type"] != "null");
        if concrete > 1 {
            obj.insert("anyOf".into(), branches);
            return;
        }
        if let Some(Value::Object(child)) = a.pop() {
            obj.extend(child)
        }
    }
    obj.remove("nullable");
    if !obj.contains_key("$ref") {
        let inferred = if let Some(types) = obj.get("type").and_then(Value::as_array) {
            Some(
                types
                    .iter()
                    .filter_map(Value::as_str)
                    .find(|&t| t != "null" && !t.is_empty())
                    .unwrap_or("string")
                    .to_owned(),
            )
        } else if obj.get("type").is_some_and(|v| !v.is_null() && v != "") {
            None
        } else if ["properties", "required", "additionalProperties"]
            .iter()
            .any(|k| obj.contains_key(*k))
        {
            Some("object".into())
        } else if obj.contains_key("items") || obj.contains_key("prefixItems") {
            Some("array".into())
        } else if let Some(first) = obj
            .get("enum")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        {
            Some(
                if first.is_boolean() {
                    "boolean"
                } else if first.is_u64() || first.is_i64() {
                    "integer"
                } else if first.is_number() {
                    "number"
                } else {
                    "string"
                }
                .into(),
            )
        } else if ["if", "then", "else"].iter().any(|k| obj.contains_key(*k)) {
            None
        } else {
            Some("string".into())
        };
        if let Some(s) = inferred {
            obj.insert("type".into(), Value::String(s));
        }
    }
    if matches!(
        obj.get("type").and_then(Value::as_str),
        Some("string" | "boolean" | "number" | "integer")
    ) {
        if let Some(list) = obj.get_mut("enum").and_then(Value::as_array_mut) {
            list.retain(|v| !v.is_null() && v != "");
            if list.is_empty() {
                obj.remove("enum");
            }
        }
    }
    if node["type"] == "object" {
        required(node)
    }
}
pub fn sanitize_moonshot_tool_parameters(parameters: &Value) -> Value {
    let mut v = parameters.clone();
    if !v.is_object() {
        return json!({"type":"object","required":[],"properties":{}});
    }
    repair(&mut v);
    v["type"] = json!("object");
    object_edits::Repaired(&mut v)
        .setdefault_properties()
        .expect("object schema");
    required(&mut v);
    v
}
pub fn sanitize_moonshot_tools(tools: &mut [Value]) {
    for tool in tools {
        if let Some(func) = tool.get_mut("function").filter(|v| v.is_object()) {
            func["parameters"] = sanitize_moonshot_tool_parameters(&func["parameters"])
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Node {
        enum_field ["enum"],
        properties,
        required,
        type_field ["type"],
    }
    Tool {
        function,
    }
}

crate::native::inputs::required! {
    Node {
        enum_field ["enum"],
    }
    Repaired {
        any_of ["anyOf"],
        enum_field ["enum"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Bare {
        moonshot ["moonshot"],
    }
    Node {
        additional_properties ["additionalProperties"],
        else_field ["else"],
        if_field ["if"],
        items ["items"],
        prefix_items ["prefixItems"],
        properties ["properties"],
        required ["required"],
        then ["then"],
        type_field ["type"],
    }
    Repaired {
        any_of ["anyOf"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fn {
        parameters,
    }
    Repaired {
        enum_field ["enum"],
        type_field ["type"],
    }
}

crate::native::inputs::edits! {
    Repaired {
        pop_enum_field remove ["enum"],
        pop_nullable remove ["nullable"] => null,
        pop_type_field remove ["type"] => null,
        setdefault_properties insert ["properties"] => {},
    }
}

crate::native::inputs::assign! {
    Node {
        set_required ["required"],
    }
    Repaired {
        set_any_of ["anyOf"],
        set_enum ["enum"],
        set_type ["type"] => "object",
    }
}

crate::native::inputs::checks! {
    Repaired {
        type_is_object ["type"] eq => "object",
    }
}
