//! Offline JSON Schema subset. Unsupported constraints and external references fail closed.
use serde_json::Value;
fn type_matches(t: &str, v: &Value) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "null" => v.is_null(),
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.as_f64().is_some_and(|x| x.fract() == 0.0),
        "boolean" => v.is_boolean(),
        _ => false,
    }
}
fn valid_type(v: &Value) -> bool {
    matches!(
        v.as_str(),
        Some("array" | "object" | "null" | "boolean" | "string" | "number" | "integer")
    )
}
fn unique_strings(items: &[Value]) -> bool {
    let mut seen = std::collections::HashSet::new();
    items
        .iter()
        .all(|v| v.as_str().is_some_and(|s| seen.insert(s)))
}
fn check(s: &Value, depth: usize) -> Result<(), String> {
    if depth > 64 {
        return Err("schema nesting limit exceeded".into());
    }
    if s.is_boolean() {
        return Ok(());
    }
    let obj = s.as_object().ok_or("invalid schema object")?;
    for (k, x) in obj {
        let valid = match k.as_str() {
            "title" | "description" | "$comment" | "$schema" | "$id" => x.is_string(),
            "examples" | "default" | "const" => true,
            "type" => {
                valid_type(x)
                    || x.as_array().is_some_and(|a| {
                        !a.is_empty() && unique_strings(a) && a.iter().all(valid_type)
                    })
            }
            "enum" => x.as_array().is_some_and(|a| !a.is_empty()),
            "required" => x.as_array().is_some_and(|a| unique_strings(a)),
            "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" => x.is_number(),
            "minLength" | "maxLength" | "minItems" | "maxItems" | "minProperties"
            | "maxProperties" => x.is_u64(),
            "items" | "additionalProperties" | "not" => {
                check(x, depth + 1)?;
                true
            }
            "properties" => {
                for sub in x.as_object().ok_or("invalid properties")?.values() {
                    check(sub, depth + 1)?;
                }
                true
            }
            "oneOf" | "allOf" | "anyOf" => {
                let subs = x.as_array().ok_or("invalid composite schema")?;
                for sub in subs {
                    check(sub, depth + 1)?;
                }
                !subs.is_empty()
            }
            _ => return Err("unsupported JSON Schema keyword".into()),
        };
        if !valid {
            return Err(format!("invalid {k} constraint"));
        }
    }
    Ok(())
}
pub fn coerce_output_schema(raw: &Value) -> Result<Option<Value>, String> {
    if raw.is_null() {
        return Ok(None);
    }
    let s = if let Some(text) = raw.as_str() {
        serde_json::from_str(text).map_err(|_| "invalid output_schema JSON")?
    } else {
        raw.clone()
    };
    if !s.is_object() {
        return Err("output_schema must be an object".into());
    }
    check(&s, 0)?;
    Ok(Some(s))
}
pub fn append_output_contract(context: &str, schema: &Value) -> String {
    let base = context.trim_end();
    let sep = if base.is_empty() { "" } else { "\n\n" };
    format!("{base}{sep}OUTPUT CONTRACT\nReturn only JSON matching this schema. Omit prose and code fences.\n{}",serde_json::to_string_pretty(schema).unwrap_or_default())
}
pub fn extract_json_candidate(text: &str) -> &str {
    let mut t = text.trim();
    let fence = "\x60\x60\x60";
    if t.starts_with(fence) {
        t = t.split_once('\n').map(|(_, body)| body).unwrap_or(t);
        t = t.strip_suffix(fence).unwrap_or(t).trim();
        if t.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("json\n")) {
            t = &t[5..];
        }
    }
    if serde_json::from_str::<Value>(t).is_ok() {
        return t;
    }
    let mut spans = Vec::new();
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(i), Some(j)) = (t.find(open), t.rfind(close)) {
            if i < j {
                spans.push((i, &t[i..=j]));
            }
        }
    }
    spans.sort_by_key(|p| p.0);
    spans
        .iter()
        .find(|p| serde_json::from_str::<Value>(p.1).is_ok())
        .or_else(|| spans.first())
        .map(|p| p.1)
        .unwrap_or(t)
}
fn visit(v: &Value, s: &Value, path: &str, errors: &mut Vec<String>) {
    if errors.len() >= 10 {
        return;
    }
    if s == false
        || s["type"].as_str().is_some_and(|t| !type_matches(t, v))
        || s["type"].as_array().is_some_and(|types| {
            !types
                .iter()
                .any(|t| t.as_str().is_some_and(|t| type_matches(t, v)))
        })
        || s.get("const").is_some_and(|x| x != v)
        || s["enum"].as_array().is_some_and(|a| !a.contains(v))
    {
        errors.push(format!("{path} does not match the required value or type"));
        return;
    }
    let accepts = |sub: &Value| {
        let mut e = Vec::new();
        visit(v, sub, path, &mut e);
        e.is_empty()
    };
    if s.get("not").is_some_and(accepts) {
        errors.push(format!("{path} matches a prohibited value"));
    }
    for key in ["allOf", "anyOf", "oneOf"] {
        if let Some(a) = s[key].as_array() {
            let n = a.iter().filter(|x| accepts(x)).count();
            if match key {
                "allOf" => n != a.len(),
                "anyOf" => n == 0,
                _ => n != 1,
            } {
                errors.push(format!("{path} violates {key}"));
            }
        }
    }
    if let Some(n) = v.as_f64() {
        if s["minimum"].as_f64().is_some_and(|m| n < m)
            || s["maximum"].as_f64().is_some_and(|m| n > m)
            || s["exclusiveMinimum"].as_f64().is_some_and(|m| n <= m)
            || s["exclusiveMaximum"].as_f64().is_some_and(|m| n >= m)
        {
            errors.push(format!("{path} is outside numeric bounds"));
        }
    }
    let size = v
        .as_str()
        .map(|x| ("Length", x.chars().count()))
        .or_else(|| v.as_array().map(|a| ("Items", a.len())))
        .or_else(|| v.as_object().map(|m| ("Properties", m.len())));
    if let Some((key, n)) = size {
        if s[format!("min{key}")]
            .as_u64()
            .is_some_and(|m| m > n as u64)
            || s[format!("max{key}")]
                .as_u64()
                .is_some_and(|m| m < n as u64)
        {
            errors.push(format!("{path} violates size bounds"));
        }
    }
    if let Some(obj) = v.as_object() {
        for k in s["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !obj.contains_key(k) && errors.len() < 10 {
                errors.push(format!("{path}.{k} is required"));
            }
        }
        for (k, item) in obj {
            if let Some(sub) = s["properties"]
                .get(k)
                .or_else(|| s.get("additionalProperties"))
            {
                visit(item, sub, &format!("{path}.{k}"), errors);
            }
        }
    }
    if let (Some(a), Some(sub)) = (v.as_array(), s.get("items")) {
        for (i, item) in a.iter().enumerate() {
            visit(item, sub, &format!("{path}[{i}]"), errors);
        }
    }
}
pub fn validate_output(text: &str, schema: &Value) -> Result<Value, Vec<String>> {
    check(schema, 0).map_err(|e| vec![e])?;
    let candidate = extract_json_candidate(text);
    if candidate.trim().is_empty() {
        return Err(vec![
            "Response was empty — expected a JSON object matching the schema.".into(),
        ]);
    }
    let v: Value = serde_json::from_str(candidate)
        .map_err(|_| vec!["Response is not valid JSON".to_string()])?;
    let mut errors = Vec::new();
    visit(&v, schema, "$", &mut errors);
    errors.truncate(10);
    if errors.is_empty() {
        Ok(v)
    } else {
        Err(errors)
    }
}
pub fn build_retry_message(errors: &[String]) -> String {
    format!(
        "The output contract rejected the response.\n- {}\nReturn only the corrected JSON.",
        errors.join("\n- ")
    )
}

#[test]
fn schema_union_and_empty_answer() {
    use serde_json::json;
    let schema = coerce_output_schema(&json!({"type":["string","null"]}))
        .unwrap()
        .unwrap();
    assert!(validate_output("null", &schema).is_ok());
    assert!(validate_output("\"abc\"", &schema).is_ok());
    assert!(validate_output("5", &schema).is_err());
    assert!(validate_output(" ", &schema).unwrap_err()[0].contains("empty"));
    for bad in [
        json!({"type":[]}),
        json!({"type":["null","null"]}),
        json!({"required":["a","a"]}),
    ] {
        assert!(coerce_output_schema(&bad).is_err());
    }
}
