pub fn is_current_profile(profile: Option<&str>) -> bool {
    profile.is_none_or(|s| s.trim().is_empty() || s.trim().eq_ignore_ascii_case("current"))
}
pub fn serving_profile_name<'a>(profile: Option<&'a str>, current: &'a str) -> &'a str {
    if is_current_profile(profile) {
        current
    } else {
        profile.unwrap_or(current).trim()
    }
}

crate::hermes_cli::config::readers! {
    Config {
        approvals,
    }
}

crate::native::inputs::fields! {
    Payload {
        data,
    }
}

crate::native::inputs::required! {
    Entry {
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Aux {
        model || "unknown",
        task || "",
    }
    Config {
        approvals,
    }
    Item {
        id,
    }
    Row {
        input_tokens || 0,
        model || "unknown",
        output_tokens || 0,
    }
}

crate::native::inputs::edits! {
    Target {
        setdefault_aux_tasks insert ["aux_tasks"] => [],
    }
}

use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) fn volume(row: &Value) -> u64 {
    row["input_tokens"]
        .as_u64()
        .unwrap_or_default()
        .saturating_add(row["output_tokens"].as_u64().unwrap_or_default())
}
pub(crate) fn model_name(row: &Value) -> &str {
    row["model"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
}
pub(crate) fn add_usage(dst: &mut Value, src: &Value) {
    for key in ["input_tokens", "output_tokens", "api_calls"] {
        dst[key] = dst[key]
            .as_u64()
            .unwrap_or_default()
            .saturating_add(src[key].as_u64().unwrap_or_default())
            .into();
    }
    dst["estimated_cost"] = (dst["estimated_cost"].as_f64().unwrap_or_default()
        + src["estimated_cost"].as_f64().unwrap_or_default())
    .into();
}

/// Auxiliary requests can use a different model from the main conversation.
/// Do not count a second session for summarization or vision.
pub fn merge_auxiliary(mut models: Vec<Value>, aux: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let mut index: BTreeMap<String, usize> = models
        .iter()
        .enumerate()
        .map(|(i, row)| (model_name(row).into(), i))
        .collect();
    let mut tasks = BTreeMap::new();
    for row in aux {
        let name = model_name(row);
        let task = row["task"].as_str().unwrap_or_default();
        let pos = *index.entry(name.into()).or_insert_with(|| {
            models.push(json!({"model":name,"sessions":0}));
            models.len() - 1
        });
        let target = &mut models[pos];
        add_usage(target, row);
        let mut item = json!({"task":task});
        add_usage(&mut item, row);
        if !target["aux_tasks"].is_array() {
            target["aux_tasks"] = json!([])
        }
        if let Some(list) = target["aux_tasks"].as_array_mut() {
            list.push(item)
        }
        let summary = tasks
            .entry(task)
            .or_insert_with(|| json!({"task":task,"models":[]}));
        add_usage(summary, row);
        if let Some(names) = summary["models"].as_array_mut() {
            if !names.iter().any(|v| v == name) {
                names.push(name.into())
            }
        }
    }
    let mut tasks: Vec<_> = tasks.into_values().collect();
    for rows in [&mut models, &mut tasks] {
        rows.sort_by_key(|row| std::cmp::Reverse(volume(row)));
    }
    (models, tasks)
}
