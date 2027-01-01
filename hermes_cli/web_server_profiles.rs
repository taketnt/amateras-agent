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

/// Refresh installed badges from the profile lock without exposing local paths or credentials.
pub fn installed_hub_identifiers(lock: &Value) -> Value {
    let mut out = serde_json::Map::new();
    let mut aliases = Vec::new();
    if let Some(rows) = lock["installed"].as_object() {
        for (folder, item) in rows {
            let Some(key) = item["identifier"].as_str().filter(|s| !s.trim().is_empty()) else {
                continue;
            };
            let public = serde_json::json!({"name":item["name"].as_str().unwrap_or(folder),
 "trust_level":item["trust_level"].as_str(),"scan_verdict":item["scan_verdict"].as_str()});
            if item["source"] == "clawhub" {
                let slug = match key.split_once('/') {
                    Some((prefix, slug)) if prefix == "clawhub" || prefix.starts_with('@') => slug,
                    Some(_) => "",
                    None => key,
                };
                if !slug.is_empty()
                    && slug
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                {
                    aliases.push((format!("clawhub/{slug}"), public.clone()));
                }
            }
            out.insert(key.to_owned(), public);
        }
    }
    for (key, row) in aliases {
        out.entry(key).or_insert(row);
    }
    Value::Object(out)
}

/// Local action log key. The digest distinguishes profiles and identifiers sharing a slug.
pub fn hub_action_name(verb: &str, key: &str, profile: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    if !matches!(verb, "install" | "uninstall") {
        return None;
    }
    let mut slug = key
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    slug.truncate(48);
    if slug.is_empty() {
        slug = "skill".into()
    }
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("{}:{key}", profile.trim().to_lowercase()))
    );
    Some(format!("skills-{verb}-{slug}-{}", &digest[..8]))
}
