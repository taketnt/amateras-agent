//! Validate names immediately before invocation. Permission checks and schema
//! type checks are separate from this pass.
use serde_json::{json, Map, Value};

/// Borrowed registration metadata. A failed dynamic lookup returns None.
pub struct ToolEntry<'a> {
    pub name: &'a str,
    pub schema: &'a Value,
    pub builtin: bool,
    pub strict_args: bool,
    pub compat_args: &'a [&'a str],
    pub self_checked_args: &'a [&'a str],
    pub dynamic_schema_overrides: Option<&'a dyn Fn() -> Option<Value>>,
}
impl<'a> ToolEntry<'a> {
    pub fn new(name: &'a str, schema: &'a Value, builtin: bool) -> Self {
        Self {
            name,
            schema,
            builtin,
            strict_args: false,
            compat_args: &[],
            self_checked_args: &[],
            dynamic_schema_overrides: None,
        }
    }
}
fn open_root(params: &Value) -> bool {
    ["anyOf", "oneOf", "allOf", "$ref", "patternProperties"]
        .iter()
        .any(|k| params.get(*k).is_some())
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn served_parameters(entry: &ToolEntry<'_>, params: &Value) -> Option<Value> {
    let overrides = (entry.dynamic_schema_overrides?)()?;
    let mut live = overrides["parameters"].clone();
    if !live.is_object() {
        return Some(params.clone());
    }
    let mut fields = params["properties"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let Some(extra) = live["properties"].as_object() {
        fields.extend(extra.clone())
    }
    live["properties"] = Value::Object(fields);
    Some(live)
}
fn missing_and_unknown(
    entry: &ToolEntry<'_>,
    params: &Value,
    args: &Map<String, Value>,
) -> (Vec<String>, Vec<String>) {
    let compat = |name: &str| entry.builtin && entry.compat_args.contains(&name);
    let unknown = args
        .keys()
        .filter(|k| params["properties"].get(*k).is_none() && !compat(k))
        .cloned()
        .collect();
    let missing = if entry.builtin && !args.keys().any(|k| compat(k)) {
        params["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|k| !args.contains_key(*k) && !entry.self_checked_args.contains(k))
            .map(str::to_owned)
            .collect()
    } else {
        vec![]
    };
    (missing, unknown)
}
fn with_choices(key: &str, properties: &Value) -> String {
    let Some(items) = properties[key]["enum"].as_array().filter(|a| !a.is_empty()) else {
        return key.to_owned();
    };
    let values = items
        .iter()
        .map(|v| match v {
            Value::String(s) => s.clone(),
            Value::Bool(true) => "True".into(),
            Value::Bool(false) => "False".into(),
            Value::Null => "None".into(),
            _ => v.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{key} (one of: {values})")
}
pub fn check_tool_args(
    entry: Option<&ToolEntry<'_>>,
    args: &Value,
) -> (Option<String>, Vec<String>, String) {
    let skip = || (None, Vec::new(), String::new());
    let (Some(e), Some(args)) = (entry, args.as_object()) else {
        return skip();
    };
    let mut params = &e.schema["parameters"];
    if !params.is_object() || open_root(params) {
        return skip();
    }
    if e.builtin {
        if params["properties"]
            .as_object()
            .is_none_or(|p| p.is_empty())
            || truthy(&params["additionalProperties"])
        {
            return skip();
        }
    } else if params["additionalProperties"] != false
        || params.get("properties").is_some_and(|v| !v.is_object())
    {
        return skip();
    }
    let (mut missing, mut unknown) = missing_and_unknown(e, params, args);
    let live;
    if (!missing.is_empty() || !unknown.is_empty()) && e.dynamic_schema_overrides.is_some() {
        let Some(merged) = served_parameters(e, params) else {
            return skip();
        };
        live = merged;
        params = &live;
        if !e.builtin
            && (open_root(params)
                || params
                    .get("additionalProperties")
                    .is_some_and(|v| v != false))
        {
            return skip();
        }
        (missing, unknown) = missing_and_unknown(e, params, args);
    }
    let mut valid = params["properties"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let name = e.name;
    if !e.builtin {
        if unknown.is_empty() {
            return skip();
        }
        if valid.is_empty() {
            valid = "none".into()
        }
        let unwrap = if unknown.iter().any(|k| k == "arguments") {
            " Do not wrap the arguments in an \"arguments\" field (that shape is only for tool_call); pass each one at the top level."
        } else {
            ""
        };
        let message=format!("{}: not a parameter of {name}. The tool was NOT invoked. Valid parameters: {valid}.{unwrap}",unknown.join(", "));
        let mut error = json!({"error":message});
        if e.strict_args {
            error["error_type"] = json!("invalid_arguments")
        }
        return (Some(error.to_string()), vec![], String::new());
    }
    if !missing.is_empty() {
        let keys = missing
            .iter()
            .map(|k| with_choices(k, &params["properties"]))
            .collect::<Vec<_>>()
            .join(", ");
        let message=format!("{name} is missing required argument(s): {keys}. The tool was NOT invoked. Valid parameters: {valid}.");
        return (Some(json!({"error":message}).to_string()), vec![], valid);
    }
    (None, unknown, valid)
}
pub fn flag_unknown_args(result: String, name: &str, unknown: &[String], valid: &str) -> String {
    if unknown.is_empty() {
        return result;
    }
    let Ok(Value::Object(mut payload)) = serde_json::from_str(&result) else {
        return result;
    };
    let warning = format!(
        "{}: not a parameter of {name} and was probably ignored. Valid parameters: {valid}.",
        unknown.join(", ")
    );
    let combined = match payload.get("_warning").filter(|v| truthy(v)) {
        Some(Value::String(old)) if !old.contains(&warning) => format!("{old}\n{warning}"),
        Some(_) => return result,
        None => warning,
    };
    payload.insert("_warning".into(), Value::String(combined));
    Value::Object(payload).to_string()
}
pub fn call_with_arg_checks(
    entry: Option<&ToolEntry<'_>>,
    args: &Value,
    call: impl FnOnce(&Value) -> String,
) -> String {
    let (refusal, unknown, valid) = check_tool_args(entry, args);
    if let Some(error) = refusal {
        return error;
    }
    let result = call(args);
    if let Some(e) = entry {
        flag_unknown_args(result, e.name, &unknown, &valid)
    } else {
        result
    }
}

crate::native::inputs::fields! {
    Params {
        additional_properties ["additionalProperties"],
        required,
    }
    Payload {
        warning ["_warning"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Spec {
        enum_field ["enum"],
    }
}

crate::native::inputs::required! {
    Params {
        properties,
    }
    Served {
        properties,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Unknown {
        arguments ["arguments"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Live {
        properties || {},
    }
    Served {
        additional_properties ["additionalProperties"] => false,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_warning ["_warning"],
    }
}

crate::native::inputs::checks! {
    Params {
        additional_properties_is_not_false ["additionalProperties"] ne => false,
        has_additional_properties ["additionalProperties"] truthy,
    }
}
