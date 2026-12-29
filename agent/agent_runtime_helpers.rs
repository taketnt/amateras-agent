pub use super::think_scrubber::strip_think_blocks;
use serde_json::{json, Value};
pub fn merge_user_content(previous: &Value, current: &Value) -> Option<Value> {
    if let (Some(a), Some(b)) = (previous.as_str(), current.as_str()) {
        return Some(
            format!(
                "{a}{}{b}",
                if a.is_empty() || b.is_empty() {
                    ""
                } else {
                    "\n\n"
                }
            )
            .into(),
        );
    }
    let mut parts = Vec::new();
    for side in [previous, current] {
        match side {
            Value::Array(a) => parts.extend_from_slice(a),
            Value::String(s) => {
                if !s.is_empty() {
                    parts.push(json!({"type":"text","text":s}))
                }
            }
            _ => return None,
        }
    }
    Some(Value::Array(parts))
}
pub fn drop_thinking_only_and_merge_users(
    messages: &[Value],
    nudge: Option<&str>,
    thinking_only: impl Fn(&Value) -> bool,
    merge_metadata: impl Fn(&mut Value, &Value),
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for row in messages {
        let user = row["role"] == "user";
        if (user && nudge.is_some_and(|s| row["content"] == s))
            || (row["role"] == "assistant" && thinking_only(row))
        {
            continue;
        }
        if let Some(last) = out.last_mut().filter(|m| user && m["role"] == "user") {
            if let Some(body) = merge_user_content(&last["content"], &row["content"]) {
                merge_metadata(last, row);
                last["content"] = body;
                continue;
            }
        }
        out.push(row.clone())
    }
    out
}
pub fn cache_ttl_means_disabled(ttl: &Value) -> bool {
    ttl.is_null()
        || ttl == false
        || ttl.as_str().is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "off" | "false" | "disabled" | "no" | "none"
            )
        })
}
pub fn prompt_caching_disabled_from_config(cfg: &Value) -> bool {
    cfg["prompt_caching"]
        .get("cache_ttl")
        .is_some_and(cache_ttl_means_disabled)
}
