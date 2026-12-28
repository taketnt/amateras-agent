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

/// Interpret the bridge envelope for history matching only. Never dispatch a tool.
pub fn normalize_tool_call_entries(args: &Value) -> Result<Vec<Entry>, String> {
    let calls = if args["calls"].is_null() {
        args.clone()
    } else {
        decode(&args["calls"])?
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
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("missing name at {i}"))?;
            if matches!(name, "tool_call" | "tool_describe" | "tool_search") {
                return Err(format!("nested bridge at {i}"));
            }
            let raw = &row["arguments"];
            let arguments = if raw.is_null() || raw.as_str().is_some_and(|s| s.trim().is_empty()) {
                Value::Object(Default::default())
            } else {
                decode(raw)?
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
