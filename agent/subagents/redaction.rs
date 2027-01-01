//! Caller-supplied egress scrubber. Missing or failed redaction withholds the payload.
use super::output_schema::{extract_json_candidate, validate_output};
use serde_json::{json, Value};
pub const REDACTION_UNAVAILABLE: &str = "[REDACTED - redaction failed]";
pub type Scrub<'a> = dyn Fn(&str) -> Option<String> + 'a;
pub fn redact_child_text(text: &str, scrub: &Scrub<'_>) -> String {
    if text.is_empty() {
        return String::new();
    }
    scrub(text).unwrap_or_else(|| REDACTION_UNAVAILABLE.into())
}
fn secret(k: &str) -> bool {
    let key = k.to_ascii_lowercase().replace(['-', ' ', '_'], "");
    [
        "password",
        "credential",
        "apikey",
        "secret",
        "authorization",
        "cookie",
        "privatekey",
        "passphrase",
        "bearer",
        "accesstoken",
        "refreshtoken",
    ]
    .iter()
    .any(|s| key.contains(*s))
        || key.ends_with("token")
}
fn walk(v: &Value, scrub: &Scrub<'_>, depth: usize, schema: Option<&Value>) -> Value {
    if depth > 64 {
        return json!(REDACTION_UNAVAILABLE);
    }
    match v {
        Value::Object(obj) => {
            let mut out = json!({});
            for (k, item) in obj {
                let key = redact_child_text(k, scrub);
                if key == REDACTION_UNAVAILABLE || out.get(&key).is_some() {
                    return json!(REDACTION_UNAVAILABLE);
                }
                out[key] = if secret(k) {
                    json!("[REDACTED]")
                } else if k == "summary"
                    && (schema.is_some() || obj.contains_key("schema_valid"))
                    && item.is_string()
                {
                    let text = item.as_str().unwrap_or("");
                    let candidate = extract_json_candidate(text);
                    if let (Ok(parsed), Some(i)) = (
                        serde_json::from_str::<Value>(candidate),
                        text.find(candidate),
                    ) {
                        let safe = walk(&parsed, scrub, depth + 1, None);
                        let body = if parsed == safe {
                            candidate.to_string()
                        } else {
                            safe.to_string()
                        };
                        json!(format!(
                            "{}{}{}",
                            redact_child_text(&text[..i], scrub),
                            body,
                            redact_child_text(&text[i + candidate.len()..], scrub)
                        ))
                    } else {
                        json!(redact_child_text(text, scrub))
                    }
                } else {
                    walk(item, scrub, depth + 1, None)
                };
            }
            if obj.contains_key("schema_valid")
                && (out["summary"] != v["summary"] || schema.is_some())
            {
                let valid = schema.is_some_and(|s| {
                    validate_output(out["summary"].as_str().unwrap_or(""), s).is_ok()
                });
                out["schema_valid"] = json!(valid);
                if let Some(m) = out.as_object_mut() {
                    m.remove("schema_errors");
                    m.remove("schema_note");
                }
                if !valid {
                    out["schema_errors"]=json!(["Delivered summary could not be validated against the original output schema."]);
                    out["schema_note"] = json!("Do not treat this output as validated.");
                }
            }
            out
        }
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|item| walk(item, scrub, depth + 1, None))
                .collect(),
        ),
        Value::String(s) => json!(redact_child_text(s, scrub)),
        _ => v.clone(),
    }
}
pub fn redact_child_value(v: &Value, scrub: &Scrub<'_>) -> Value {
    walk(v, scrub, 0, None)
}
pub fn redact_child_result(v: &Value, schema: Option<&Value>, scrub: &Scrub<'_>) -> Value {
    walk(v, scrub, 0, schema)
}
pub fn redact_completion_event(v: &Value, scrub: &Scrub<'_>) -> Value {
    walk(v, scrub, 0, None)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        summary,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Result {
        schema_valid ["schema_valid"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cleaned {
        summary,
    }
}

crate::native::inputs::edits! {
    Cleaned {
        pop_schema_errors remove ["schema_errors"] => null,
        pop_schema_note remove ["schema_note"] => null,
    }
}

crate::native::inputs::assign! {
    Cleaned {
        set_schema_errors ["schema_errors"],
        set_schema_note ["schema_note"],
        set_schema_valid ["schema_valid"],
    }
}
