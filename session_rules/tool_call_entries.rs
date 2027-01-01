use crate::utils::text::whitespace;
use serde_json::Value;

pub fn canonical_name(name: &str) -> &str {
    match name {
        "todo" => "todo_list",
        "cronjob" => "cronjob_manage",
        "process" => "process_manage",
        "tour" => "gui_tour",
        "tip" => "show_tip",
        other => other,
    }
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub arguments: Value,
}

pub(super) fn decode(value: &Value) -> Result<Value, String> {
    match value.as_str() {
        Some(raw) => serde_json::from_str(raw).map_err(|e| e.to_string()),
        None => Ok(value.clone()),
    }
}

// Some saved calls contain literal line breaks or tabs inside JSON strings.
// Keep normal JSON decoding strict for other consumers.
fn decode_history(value: &Value) -> Result<Value, String> {
    let Some(raw) = value.as_str() else {
        return Ok(value.clone());
    };
    if let Ok(parsed) = serde_json::from_str(raw) {
        return Ok(parsed);
    }
    use std::fmt::Write;
    let mut quoted = false;
    let mut escaped = false;
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if escaped {
            escaped = false;
        } else if c == '"' {
            quoted = !quoted;
        } else if quoted && c == '\\' {
            escaped = true;
        } else if quoted && c < ' ' {
            write!(out, "\\u{:04x}", u32::from(c)).unwrap();
            continue;
        }
        out.push(c);
    }
    serde_json::from_str(&out).map_err(|e| e.to_string())
}

/// Interpret the bridge envelope for history matching only. Never dispatch a tool.
pub fn normalize_tool_call_entries(args: &Value) -> Result<Vec<Entry>, String> {
    let calls = if args["calls"].is_null() {
        if !args.is_object() {
            return Err("expected call object".into());
        }
        args.clone()
    } else {
        decode_history(&args["calls"])?
    };
    let rows = match calls {
        Value::Array(rows) if !rows.is_empty() => rows,
        Value::Object(_) => vec![calls],
        _ => return Err("expected non-empty calls".into()),
    };
    rows.into_iter()
        .enumerate()
        .map(|(i, row)| {
            let name = row["name"]
                .as_str()
                .map(|s| s.trim_matches(whitespace))
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("missing name at {i}"))?;
            if matches!(name, "tool_call" | "tool_describe" | "tool_search") {
                return Err(format!("nested bridge at {i}"));
            }
            let raw = &row["arguments"];
            let arguments = if raw.is_null()
                || raw
                    .as_str()
                    .is_some_and(|s| s.trim_matches(whitespace).is_empty())
            {
                Value::Object(Default::default())
            } else {
                decode_history(raw)?
            };
            if !arguments.is_object() {
                return Err(format!("expected argument object at {i}"));
            }
            Ok(Entry {
                name: name.into(),
                arguments,
            })
        })
        .collect()
}

crate::native::inputs::fields! {
    Args {
        arguments,
        calls,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        arguments,
        name || "",
    }
}

crate::native::inputs::normalized! {
    Args {
        name_strip ["name"] trim true true => "",
    }
    Raw {
        name_strip ["name"] trim true true => "",
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn history_controls() {
        use serde_json::json;
        for input in [
            json!({"calls":"[{\"name\":\"todo\",\"arguments\":{\"s\":\"a\nb\"}}]"}),
            json!({"name":"\u{1f}todo","arguments":"{\"s\":\"a\nb\"}"}),
        ] {
            let entries = normalize_tool_call_entries(&input).unwrap();
            assert_eq!(entries[0].arguments["s"], "a\nb");
            assert_eq!(canonical_name(&entries[0].name), "todo_list");
        }
        for input in [
            json!({"calls":[]}),
            json!({"name":"\u{1f}tool_search"}),
            json!({"name":4}),
            json!({"name":"todo","arguments":"{\"s\":\"\\q\"}"}),
            json!({"calls":[{"name":"todo"},{"name":"tool_call"}]}),
        ] {
            assert!(normalize_tool_call_entries(&input).is_err());
        }
    }
}
