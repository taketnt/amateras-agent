//! Normalize provider-visible tool schemas without mutating registry definitions.
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

fn object() -> Value {
    json!({"type":"object","properties":{},"required":[]})
}
fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}
pub fn sanitize_property_key(key: &str) -> String {
    if key.is_empty() {
        return "param".into();
    }
    key.chars()
        .take(64)
        .map(|c| if allowed(c) { c } else { '_' })
        .collect()
}
fn renames(node: &Value) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(props) = node["properties"].as_object() else {
        return out;
    };
    let valid = |s: &str| !s.is_empty() && s.len() <= 64 && s.chars().all(allowed);
    let mut taken: HashSet<String> = props.keys().filter(|k| valid(k)).cloned().collect();
    for key in props.keys().filter(|k| !valid(k)) {
        let base = sanitize_property_key(key);
        let mut candidate = base.clone();
        let mut i = 2;
        while taken.contains(&candidate) {
            let suffix = format!("_{i}");
            candidate = format!("{}{suffix}", &base[..base.len().min(64 - suffix.len())]);
            i += 1;
        }
        taken.insert(candidate.clone());
        out.insert(key.clone(), candidate);
    }
    out
}
pub(super) fn pointer(reference: &str) -> Option<String> {
    let mut bytes = reference.strip_prefix('#')?.bytes();
    let mut raw = vec![];
    while let Some(b) = bytes.next() {
        raw.push(if b == b'%' {
            let a = (bytes.next()? as char).to_digit(16)?;
            let b = (bytes.next()? as char).to_digit(16)?;
            (16 * a + b) as u8
        } else {
            b
        });
    }
    let p = String::from_utf8(raw).ok()?;
    let mut chars = p.chars();
    while let Some(c) = chars.next() {
        if c == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return None;
        }
    }
    Some(p)
}
/// Only document-local references are resolved. No remote loads.
pub fn resolve_local_schema_ref(schema: &Value, root: &Value) -> Value {
    let mut current = schema;
    let mut seen = HashSet::new();
    let mut siblings = Map::new();
    while let Some(reference) = current["$ref"].as_str() {
        if !seen.insert(reference) || seen.len() > 128 {
            break;
        }
        let Some(target) = pointer(reference)
            .and_then(|p| root.pointer(&p))
            .filter(|t| t.is_object())
        else {
            break;
        };
        if let Some(fields) = current.as_object() {
            for (k, v) in fields {
                if k != "$ref" {
                    siblings.insert(k.clone(), v.clone());
                }
            }
        }
        current = target;
    }
    if siblings.is_empty() {
        return current.clone();
    }
    if let Some(fields) = current.as_object() {
        siblings.extend(fields.clone())
    }
    Value::Object(siblings)
}
pub fn unrename_tool_args(parameters: &Value, args: &mut Value) {
    fn walk(schema: &Value, args: &mut Value, root: &Value, depth: usize) {
        if depth > 128 || !args.is_object() {
            return;
        }
        let resolved = resolve_local_schema_ref(schema, root);
        let Some(props) = resolved["properties"].as_object() else {
            return;
        };
        let reverse: HashMap<_, _> = renames(&resolved)
            .into_iter()
            .map(|(k, v)| (v, k))
            .collect();
        let Some(map) = args.as_object_mut() else {
            return;
        };
        for (key, mut v) in std::mem::take(map) {
            let orig = reverse.get(&key).cloned().unwrap_or(key);
            if let Some(sub) = props.get(&orig) {
                if let Some(array) = v.as_array_mut() {
                    let items = resolve_local_schema_ref(sub, root);
                    for item in array {
                        walk(&items["items"], item, root, depth + 1)
                    }
                } else {
                    walk(sub, &mut v, root, depth + 1)
                }
            }
            map.insert(orig, v);
        }
    }
    walk(parameters, args, parameters, 0)
}
pub fn normalize_type_array(types: &[Value], out: &mut Value) {
    let nullable = types.iter().any(|v| v == "null");
    let non_null: Vec<_> = types
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| *s != "null")
        .collect();
    match non_null.as_slice() {
        [] => {
            out["type"] = json!(if nullable { "null" } else { "object" });
            return;
        }
        [ty] => out["type"] = json!(ty),
        many => out["anyOf"] = Value::Array(many.iter().map(|t| json!({"type":t})).collect()),
    }
    if nullable && out.get("nullable").is_none() {
        out["nullable"] = json!(true)
    }
}
fn sanitize_node(node: &Value) -> Value {
    if let Some(s) = node.as_str() {
        return match s {
            "string" | "number" | "integer" | "boolean" | "array" | "null" => json!({"type":s}),
            _ => object(),
        };
    }
    if let Some(a) = node.as_array() {
        return Value::Array(a.iter().map(sanitize_node).collect());
    }
    let Some(fields) = node.as_object() else {
        return node.clone();
    };
    let rename = renames(node);
    let renamed = |k: &String| rename.get(k).unwrap_or(k).clone();
    let mut out = json!({});
    for (k, v) in fields {
        match k.as_str() {
            "type" if v.is_array() => normalize_type_array(v.as_array().unwrap(), &mut out),
            "properties" | "$defs" | "definitions" | "patternProperties" | "dependentSchemas"
            | "dependencies"
                if v.is_object() =>
            {
                out[k] = Value::Object(
                    v.as_object()
                        .unwrap()
                        .iter()
                        .map(|(key, s)| {
                            let name = if k == "properties" {
                                renamed(key)
                            } else {
                                key.clone()
                            };
                            (
                                name,
                                if k == "dependencies" && !s.is_object() {
                                    s.clone()
                                } else {
                                    sanitize_node(s)
                                },
                            )
                        })
                        .collect(),
                )
            }
            "required" if v.is_boolean() => {}
            "required" if v.is_array() => {
                out[k] = Value::Array(
                    v.as_array()
                        .unwrap()
                        .iter()
                        .map(|val| match val {
                            Value::String(key) => Value::String(renamed(key)),
                            _ => val.clone(),
                        })
                        .collect(),
                )
            }
            "items"
            | "additionalItems"
            | "additionalProperties"
            | "unevaluatedItems"
            | "unevaluatedProperties"
            | "contains"
            | "propertyNames"
            | "not"
            | "if"
            | "then"
            | "else"
            | "anyOf"
            | "oneOf"
            | "allOf"
            | "prefixItems" => out[k] = sanitize_node(v),
            _ => out[k] = v.clone(),
        }
    }
    let mut required = out["required"].as_array().cloned().unwrap_or_default();
    if let Some(props) = node["properties"].as_object() {
        for (key, prop) in props {
            let name = Value::String(renamed(key));
            if prop["required"] == true && !required.contains(&name) {
                required.push(name)
            }
        }
    }
    if out["type"] == "object" {
        if !out["properties"].is_object() {
            out["properties"] = json!({})
        }
        required.retain(|r| {
            r.as_str()
                .is_some_and(|k| out["properties"].get(k).is_some())
        });
        out["required"] = Value::Array(required);
    } else if !required.is_empty() {
        out["required"] = Value::Array(required)
    }
    out
}
fn rewrite(node: &mut Value, apply: &mut impl FnMut(&mut Value)) {
    match node {
        Value::Array(a) => {
            for child in a {
                rewrite(child, apply)
            }
        }
        Value::Object(o) => {
            for child in o.values_mut() {
                rewrite(child, apply)
            }
            apply(node)
        }
        _ => {}
    }
}
fn carry_meta(from: &Value, to: &mut Value) {
    for k in ["title", "description", "default", "examples"] {
        if to.get(k).is_none()
            && from.get(k).is_some()
            && !(k == "default" && to.get("$ref").is_some())
        {
            to[k] = from[k].clone()
        }
    }
}
pub fn strip_nullable_unions(schema: &Value, keep_nullable_hint: bool) -> Value {
    let mut schema = schema.clone();
    rewrite(&mut schema, &mut |node| {
        for k in ["anyOf", "oneOf"] {
            let Some(branches) = node[k].as_array() else {
                continue;
            };
            let mut non_null = branches.iter().filter(|b| b["type"] != "null");
            let Some(branch) = non_null.next() else {
                continue;
            };
            if branches.len() < 2 || non_null.next().is_some() {
                continue;
            }
            let mut replacement = if branch.is_object() {
                branch.clone()
            } else {
                json!({})
            };
            if keep_nullable_hint && replacement.get("nullable").is_none() {
                replacement["nullable"] = json!(true)
            }
            carry_meta(node, &mut replacement);
            *node = replacement;
            break;
        }
    });
    schema
}
fn const_type(branch: &Value) -> Option<&'static str> {
    if branch
        .as_object()?
        .keys()
        .any(|k| !matches!(k.as_str(), "const" | "type" | "title" | "description"))
    {
        return None;
    }
    let ty = match &branch["const"] {
        Value::String(_) => "string",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_f64() => "number",
        Value::Number(_) => "integer",
        _ => return None,
    };
    (branch["type"].is_null() || branch["type"] == ty).then_some(ty)
}
pub fn collapse_const_unions(schema: &Value) -> Value {
    let mut schema = schema.clone();
    rewrite(&mut schema, &mut |node| {
        for k in ["anyOf", "oneOf"] {
            let Some(variants) = node[k].as_array() else {
                continue;
            };
            let choices: Vec<_> = variants
                .iter()
                .filter(|b| b["type"] != "null" || b.get("const").is_some())
                .collect();
            let Some(ty) = choices.first().and_then(|b| const_type(b)) else {
                continue;
            };
            if variants.len() > choices.len() + 1
                || choices.iter().any(|b| const_type(b) != Some(ty))
            {
                continue;
            }
            let mut replacement =
                json!({"type":ty,"enum":choices.iter().map(|b|&b["const"]).collect::<Vec<_>>()});
            if variants.len() != choices.len() {
                replacement["nullable"] = json!(true)
            }
            carry_meta(node, &mut replacement);
            *node = replacement;
            break;
        }
    });
    schema
}
pub fn sanitize_tool_schemas(tools: &[Value]) -> Vec<Value> {
    let mut tools = tools.to_vec();
    for tool in &mut tools {
        if !tool["function"].is_object() {
            continue;
        }
        let params = &mut tool["function"]["parameters"];
        if !params.is_object() {
            *params = object();
            continue;
        }
        let mut top = sanitize_node(params);
        top["type"] = json!("object");
        if !top["properties"].is_object() {
            top["properties"] = json!({})
        }
        if !top["required"].is_array() {
            top["required"] = json!([])
        }
        top = strip_nullable_unions(&top, true);
        if let Some(o) = top.as_object_mut() {
            for k in ["allOf", "anyOf", "oneOf", "enum", "not"] {
                o.remove(k);
            }
        }
        rewrite(&mut top, &mut |v| {
            if let Some(o) = v.as_object_mut() {
                if o.contains_key("$ref") {
                    o.remove("default");
                }
            }
        });
        *params = top;
    }
    tools
}
fn reactive_strip(
    tools: &mut [Value],
    mut strip: impl FnMut(&mut Map<String, Value>) -> usize,
) -> usize {
    let mut count = 0;
    for tool in tools {
        let params = if tool["function"]["parameters"].is_object() {
            tool.pointer_mut("/function/parameters")
        } else {
            tool.get_mut("parameters")
        };
        if let Some(p) = params.filter(|p| p.is_object()) {
            rewrite(p, &mut |v| {
                if let Some(o) = v.as_object_mut() {
                    count += strip(o)
                }
            });
        }
    }
    count
}
pub fn strip_pattern_and_format(tools: &mut [Value]) -> usize {
    reactive_strip(tools, |o| {
        if ["type", "anyOf", "oneOf", "allOf"]
            .iter()
            .any(|k| o.contains_key(*k))
        {
            ["pattern", "format"]
                .iter()
                .filter(|k| o.remove(**k).is_some())
                .count()
        } else {
            0
        }
    })
}
pub fn strip_slash_enum(tools: &mut [Value]) -> usize {
    reactive_strip(tools, |o| {
        if o.get("enum").and_then(Value::as_array).is_some_and(|a| {
            a.iter()
                .any(|v| v.as_str().is_some_and(|s| s.contains('/')))
        }) {
            o.remove("enum");
            1
        } else {
            0
        }
    })
}

pub fn matches_non_schema_list_keys(value: &str) -> bool {
    matches!(
        value,
        "required" | "enum" | "examples" | "dependentRequired"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        type_field ["type"],
    }
    Node {
        enum_field ["enum"],
        properties,
    }
    Tool {
        function,
        parameters,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ParamsSchema {
        properties,
    }
}

crate::native::inputs::required! {
    Branch {
        const_field ["const"],
    }
    Out {
        properties,
    }
    Sub {
        items,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Branch {
        const_field ["const"],
    }
    Value {
        null ["null"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Branch {
        type_field ["type"],
    }
    Fn {
        parameters,
    }
    Out {
        function,
        properties,
        type_field ["type"],
    }
    Sub {
        items,
    }
    Top {
        properties,
        required,
    }
}

crate::native::inputs::edits! {
    Out {
        setdefault_nullable insert ["nullable"] => true,
    }
    Replacement {
        setdefault_nullable insert ["nullable"] => true,
    }
}

crate::native::inputs::assign! {
    Fn {
        set_parameters ["parameters"],
    }
    Out {
        set_any_of ["anyOf"],
        set_properties ["properties"] => {},
        set_required ["required"],
        set_type ["type"],
    }
    Replacement {
        set_nullable ["nullable"] => true,
    }
    Top {
        set_properties ["properties"] => {},
        set_required ["required"] => [],
        set_type ["type"] => "object",
    }
}

crate::native::inputs::checks! {
    Item {
        type_is_null ["type"] eq => "null",
    }
    Out {
        type_is_object ["type"] eq => "object",
    }
}
