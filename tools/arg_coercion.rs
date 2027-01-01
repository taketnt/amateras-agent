//! Repair model-produced values against the original tool parameter schema.
//! Transform once, before both approval and dispatch.
use super::schema_sanitizer::{resolve_local_schema_ref, unrename_tool_args};
use serde_json::{json, Value};

fn expected(schema: &Value, root: &Value) -> (Vec<String>, bool) {
    match &schema["type"] {
        Value::String(t) => return (vec![t.clone()], true),
        Value::Array(a) if !a.is_empty() => {
            return (
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                false,
            )
        }
        _ => {}
    }
    for key in ["anyOf", "oneOf"] {
        let Some(branches) = schema[key].as_array().filter(|a| !a.is_empty()) else {
            continue;
        };
        let mut kinds = vec![];
        for branch in branches {
            let resolved = resolve_local_schema_ref(branch, root);
            let Some(ty) = resolved["type"].as_str().filter(|s| *s != "string") else {
                return (vec![], false);
            };
            if !kinds.iter().any(|s| s == ty) {
                kinds.push(ty.to_owned())
            }
        }
        let scalar = kinds.len() == 1;
        return (kinds, scalar);
    }
    (vec![], false)
}
fn accepts(schema: &Value, kind: &str, root: &Value, budget: &mut usize) -> bool {
    if *budget == 0 || !schema.is_object() {
        return false;
    }
    *budget -= 1;
    let schema = resolve_local_schema_ref(schema, root);
    schema["type"] == kind
        || schema["type"]
            .as_array()
            .is_some_and(|a| a.iter().any(|t| t == kind))
        || ["anyOf", "oneOf", "allOf"].iter().any(|k| {
            schema[*k]
                .as_array()
                .is_some_and(|a| a.iter().any(|s| accepts(s, kind, root, budget)))
        })
}
fn normalize(value: &mut Value, schema: &Value, root: &Value, keep_strings: bool, depth: usize) {
    if depth >= 128 || !schema.is_object() {
        return;
    }
    let schema = resolve_local_schema_ref(schema, root);
    if let Some(s) = value.as_str() {
        let s = s.trim();
        let kind = if s.starts_with('[') {
            "array"
        } else if s.starts_with('{') {
            "object"
        } else {
            return;
        };
        if (keep_strings && accepts(&schema, "string", root, &mut 128))
            || !accepts(&schema, kind, root, &mut 128)
        {
            return;
        }
        let Ok(parsed) = serde_json::from_str::<Value>(s) else {
            return;
        };
        *value = parsed;
    }
    match value {
        Value::Array(a) if schema["items"].is_object() => {
            for v in a {
                normalize(v, &schema["items"], root, keep_strings, depth + 1)
            }
        }
        Value::Object(o) => {
            if let Some(properties) = schema["properties"].as_object() {
                for (name, prop) in properties {
                    if let Some(v) = o.get_mut(name) {
                        normalize(v, prop, root, keep_strings, depth + 1)
                    }
                }
            }
        }
        _ => {}
    }
}
fn allows_null(schema: &Value) -> bool {
    schema["type"] == "null"
        || schema["nullable"] == true
        || schema["type"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == "null"))
        || ["anyOf", "oneOf"].iter().any(|k| {
            schema[*k]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v["type"] == "null"))
        })
}
/// Decimal and exponent forms must not round through f64 on their way to an integer.
fn exact_integer(text: &str) -> Option<Value> {
    let neg = text.starts_with('-');
    let s = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (mantissa, exp) = match s.split_once(['e', 'E']) {
        None => (s, 0),
        Some((m, e)) => (m, e.parse::<i32>().ok()?),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fraction}");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some(json!(0));
    }
    let shift = i64::from(exp) - fraction.len() as i64;
    let size = digits.len() as i64 + shift;
    if !(1..=20).contains(&size) {
        return None;
    }
    let number = if shift < 0 {
        let (first, rest) = digits.split_at(size as usize);
        if !rest.bytes().all(|b| b == b'0') {
            return None;
        }
        first.to_owned()
    } else {
        format!("{}{}", digits, "0".repeat(shift as usize))
    };
    if neg {
        Some(json!(format!("-{number}").parse::<i64>().ok()?))
    } else {
        Some(json!(number.parse::<u64>().ok()?))
    }
}
fn coerce(raw: &str, kinds: &[String], schema: &Value) -> Option<Value> {
    let text = raw.trim();
    if text.eq_ignore_ascii_case("null") && allows_null(schema) {
        return Some(Value::Null);
    }
    kinds.iter().find_map(|kind| match kind.as_str() {
        "boolean" if text.eq_ignore_ascii_case("true") => Some(json!(true)),
        "boolean" if text.eq_ignore_ascii_case("false") => Some(json!(false)),
        "null" if text.eq_ignore_ascii_case("null") => Some(Value::Null),
        "array" => serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_array),
        "object" => serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_object),
        "integer" | "number" => {
            if let Some(n) = exact_integer(text) {
                return Some(n);
            }
            if kind == "integer" {
                return None;
            }
            text.parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(|n| json!(n))
        }
        _ => None,
    })
}
pub fn coerce_tool_args(parameters: &Value, args: &mut Value, strict: bool) {
    let Some(props) = parameters["properties"]
        .as_object()
        .filter(|p| !p.is_empty())
    else {
        return;
    };
    unrename_tool_args(parameters, args);
    let Some(args) = args.as_object_mut() else {
        return;
    };
    for (key, value) in args {
        let Some(prop) = props.get(key).filter(|p| p.is_object()) else {
            continue;
        };
        let schema = resolve_local_schema_ref(prop, parameters);
        let (mut types, mut scalar) = expected(&schema, parameters);
        if strict
            && !scalar
            && types.iter().any(|s| s == "null")
            && types.iter().filter(|s| *s != "null").count() == 1
        {
            types.retain(|s| s != "null");
            scalar = true;
        }
        let ty = if scalar {
            types.first().map(String::as_str)
        } else {
            None
        };
        if strict && (value.is_object() || value.is_array()) {
            normalize(value, &schema, parameters, true, 0);
            continue;
        }
        if strict && (!value.is_string() || !matches!(ty, Some("integer" | "array"))) {
            continue;
        }
        if ty == Some("array") && !value.is_null() && !value.is_array() {
            if let Some(v) = value.as_str().and_then(|s| coerce(s, &types, &schema)) {
                *value = v;
                normalize(value, &schema, parameters, strict, 0);
            } else {
                let old = value.take();
                *value = Value::Array(vec![old]);
            }
        } else if let Some(s) = value.as_str() {
            if let Some(v) = coerce(s, &types, &schema) {
                *value = v;
                if value.is_object() || value.is_array() {
                    normalize(value, &schema, parameters, false, 0)
                }
            }
        } else if (ty == Some("array") && value.is_array())
            || (ty == Some("object") && value.is_object())
        {
            normalize(value, &schema, parameters, false, 0)
        }
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    PropSchema {
        type_field ["type"],
    }
    Schema {
        items,
        nullable,
        properties,
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Expected {
        null ["null"],
    }
    SchemaType {
        null ["null"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Parameters {
        properties,
    }
}

crate::native::inputs::checks! {
    Schema {
        nullable_is_true ["nullable"] eq => true,
    }
}
