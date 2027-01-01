use serde_json::{json, Value};
use std::collections::HashMap;

pub fn load_items(input: &str) -> Result<Vec<Value>, String> {
    let text = input.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    match serde_json::from_str::<Value>(text)
        .map_err(|e| format!("classify_items: input is not valid JSON: {e}"))?
    {
        Value::Array(items) => Ok(items.into_iter().filter(Value::is_object).collect()),
        Value::Object(mut map) => {
            if map.get("items").is_some_and(Value::is_array) {
                if let Some(Value::Array(items)) = map.remove("items") {
                    return Ok(items);
                }
            }
            Ok(vec![Value::Object(map)])
        }
        _ => Err("classify_items: expected a JSON list or {items: [...]}".into()),
    }
}

fn field(item: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .map(|k| &item[*k])
        .find(|v| super::super::jobs_normalize::truthy(v))
        .map(super::super::jobs_normalize::value_text)
}

pub fn item_id(item: &Value, index: usize) -> String {
    field(item, &["id", "guid", "message_id", "url", "link"])
        .unwrap_or_else(|| format!("item-{index}"))
}

pub fn build_prompt(items: &[Value], criteria: &str) -> String {
    let mut prompt = format!("USER IMPORTANCE CRITERIA:\n{criteria}\n\nITEMS:");
    for (i, item) in items.iter().enumerate() {
        let mut view = json!({});
        for key in [
            "title", "subject", "summary", "text", "body", "from", "sender", "url",
        ] {
            if let Some(v) = item.get(key) {
                view[key] = v.clone();
            }
        }
        let visible = if view == json!({}) { item } else { &view };
        let line: String = visible.to_string().chars().take(1200).collect();
        prompt.push_str(&format!("\n[{i}] {line}"));
    }
    prompt.push_str("\n\nReturn the JSON array of scores now (one object per item, same order).");
    prompt
}

pub fn parse_scores(content: &str, count: usize) -> HashMap<usize, Value> {
    let text = content.trim();
    let parsed = serde_json::from_str::<Value>(text).ok().or_else(|| {
        let range = text.find('[')?..=text.rfind(']')?;
        serde_json::from_str(text.get(range)?).ok()
    });
    let Some(Value::Array(entries)) = parsed else {
        return HashMap::new();
    };
    entries
        .into_iter()
        .filter_map(|row| {
            let i = usize::try_from(row["index"].as_u64()?).ok()?;
            (i < count).then_some((i, row))
        })
        .collect()
}

pub fn classify(
    items: &[Value],
    criteria: &str,
    threshold: i64,
    as_json: bool,
    score: impl FnOnce(&str) -> Result<String, String>,
) -> Result<String, String> {
    if items.is_empty() {
        return Ok(String::new());
    }
    let response = score(&build_prompt(items, criteria))?;
    let scores = parse_scores(&response, items.len());
    let mut blocks = Vec::new();
    let mut rows = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let Some(row) = scores.get(&i) else { continue };
        let Some(n) = row["score"].as_i64().filter(|n| *n >= threshold) else {
            continue;
        };
        let id = item_id(item, i);
        let reason = row["reason"].as_str().unwrap_or_default();
        if as_json {
            rows.push(json!({"id":id,"score":n,"reason":reason,"item":item}));
        } else {
            let title = field(item, &["title", "subject", "summary"]).unwrap_or(id);
            let mut block = format!("## [{n}/10] {title}");
            if let Some(url) = field(item, &["url", "link"]) {
                block.push_str(&format!("\n{url}"));
            }
            if !reason.is_empty() {
                block.push_str(&format!("\n_{reason}_"));
            }
            blocks.push(block);
        }
    }
    if rows.is_empty() {
        Ok(blocks.join("\n\n"))
    } else {
        serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        items,
    }
    Item {
        link || "",
        subject,
        summary,
        title,
        url,
    }
}

crate::native::inputs::required! {
    Data {
        items,
    }
    Obj {
        index_field ["index"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Item {
        title_or_subject_or_summary ["title", "subject", "summary"],
        url_or_link ["url", "link"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Obj {
        index_field ["index"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opt_in_batch_and_quiet_intervals() {
        assert_eq!(classify(&[], "", 7, false, |_| panic!()).unwrap(), "");
        let items = load_items(r#"[{"title":"A"},{"id":"B"}]"#).unwrap();
        let result = classify(&items, "urgent", 7, false, |_| {
            Ok("scores: [{\"index\":1,\"score\":7},{\"index\":0,\"score\":6}]".into())
        })
        .unwrap();
        assert_eq!(result, "## [7/10] B");
    }
}
