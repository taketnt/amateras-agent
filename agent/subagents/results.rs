//! Result reporting only. No child dispatch, external hooks, billing, or file writes.
use super::progress::Visibility;
use super::redaction::{redact_child_result, redact_child_text, Scrub};
use serde_json::{json, Value};
use std::collections::HashMap;
pub const DEFAULT_MAX_SUMMARY_CHARS: usize = 24000;
fn stringify(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                x["text"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| stringify(x))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => v.to_string(),
    }
}
pub fn looks_like_error_output(text: &str) -> bool {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        if !matches!(&v["error"], Value::Null | Value::Bool(false)) && v["error"] != "" {
            return true;
        }
        if matches!(
            v["status"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "error" | "failed" | "failure" | "timeout"
        ) {
            return true;
        }
    }
    let first = text
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    ["error:", "failed:", "traceback ", "exception:"]
        .iter()
        .any(|s| first.starts_with(*s))
}
pub fn extract_output_tail(result: &Value, access: Visibility, scrub: &Scrub<'_>) -> Vec<Value> {
    let mut tail = Vec::new();
    if !access.status || !access.tools || !access.text {
        return tail;
    }
    let Some(messages) = result["messages"].as_array() else {
        return tail;
    };
    let names: HashMap<_, _> = messages
        .iter()
        .filter(|m| m["role"] == "assistant")
        .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
        .filter_map(|t| Some((t["id"].as_str()?, t["function"]["name"].as_str()?)))
        .collect();
    for m in messages
        .iter()
        .rev()
        .filter(|m| m["role"] == "tool")
        .take(12)
    {
        let name = names
            .get(m["tool_call_id"].as_str().unwrap_or(""))
            .copied()
            .unwrap_or("tool");
        let content = redact_child_text(&stringify(&m["content"]), scrub);
        tail.push(json!({"tool":redact_child_text(name,scrub),"preview":content.chars().take(8000).collect::<String>(),"is_error":looks_like_error_output(&content)}));
    }
    tail.reverse();
    tail
}
fn target(k: &str, v: &Value, scrub: &Scrub<'_>) -> Option<String> {
    let raw = v.as_str().filter(|s| !s.is_empty())?;
    let text = if matches!(k, "endpoint" | "url" | "urls") || raw.contains("://") {
        let (scheme, rest) = raw.split_once("://")?;
        if !matches!(scheme, "http" | "https") {
            return None;
        }
        let path = rest.split(['?', '#']).next()?;
        let (authority, suffix) = path.split_at(path.find('/').unwrap_or(path.len()));
        let host = authority.rsplit('@').next().filter(|s| !s.is_empty())?;
        format!("{scheme}://{host}{suffix}")
    } else {
        raw.to_string()
    };
    Some(redact_child_text(&text, scrub).chars().take(1024).collect())
}
pub fn summarize_tool_arguments(arguments: &str, access: Visibility, scrub: &Scrub<'_>) -> Value {
    let mut keys = Vec::new();
    let mut targets = json!({});
    if access.status && access.tools && access.text {
        if let Ok(Value::Object(args)) = serde_json::from_str(arguments) {
            for (k, v) in args.into_iter().take(64) {
                keys.push(
                    redact_child_text(&k, scrub)
                        .chars()
                        .take(128)
                        .collect::<String>(),
                );
                let k = k.to_ascii_lowercase();
                if !matches!(
                    k.as_str(),
                    "cwd"
                        | "destination_path"
                        | "directory"
                        | "dst"
                        | "endpoint"
                        | "file_path"
                        | "new_path"
                        | "old_path"
                        | "path"
                        | "source_path"
                        | "src"
                        | "target_path"
                        | "url"
                        | "urls"
                ) {
                    continue;
                }
                if let Some(a) = v.as_array() {
                    let items: Vec<_> = a
                        .iter()
                        .take(16)
                        .filter_map(|x| target(&k, x, scrub))
                        .collect();
                    if !items.is_empty() {
                        targets[k] = json!(items);
                    }
                } else if let Some(s) = target(&k, &v, scrub) {
                    targets[k] = json!(s);
                }
            }
        }
    }
    json!({"argument_keys":keys,"targets":targets})
}
pub fn parent_summary_char_budget(
    context: usize,
    used: usize,
    reserve: usize,
    count: usize,
) -> Option<usize> {
    if context == 0 || used == 0 {
        return None;
    }
    let tokens = context.saturating_sub(used).saturating_sub(reserve) / 2 / count.max(1);
    Some(tokens.saturating_mul(4).max(2000))
}
pub fn shared_summary_cap(lengths: &[usize], share: usize, ceiling: usize) -> usize {
    let budget = lengths.len().saturating_mul(share);
    let (mut lo, mut hi) = (share.min(ceiling), ceiling);
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let total = lengths
            .iter()
            .map(|n| (*n).min(mid))
            .fold(0usize, usize::saturating_add);
        if total <= budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}
fn trim(text: &str, cap: usize) -> String {
    let n = text.chars().count();
    let head = cap.saturating_mul(3) / 4;
    let mut left: String = text.chars().take(head).collect();
    let mut right: String = text.chars().skip(n.saturating_sub(cap - head)).collect();
    if let Some(i) = left.rfind('\n').filter(|i| *i > left.len() / 2) {
        left.truncate(i);
    }
    if let Some(i) = right.find('\n').filter(|i| *i < right.len() / 2) {
        right.drain(..=i);
    }
    format!("{left}\n\n[... middle omitted ...]\n\n{right}\n[SUMMARY TRUNCATED] Original length {n} characters.")
}
pub fn apply_summary_budget(entries: &mut [Value], share: Option<usize>, ceiling: usize) {
    let sizes: Vec<_> = entries
        .iter()
        .filter_map(|e| e["summary"].as_str())
        .map(|s| s.chars().count())
        .filter(|n| *n > 0)
        .collect();
    let upper = sizes.iter().copied().max().unwrap_or(0);
    let upper = if ceiling == 0 {
        upper
    } else {
        ceiling.min(upper)
    };
    let mut cap = share.unwrap_or(upper).min(upper);
    if cap > 2000 && cap < upper && sizes.iter().any(|n| *n < cap) {
        cap = shared_summary_cap(&sizes, cap, upper);
    }
    for e in entries {
        if let Some(s) = e["summary"].as_str().filter(|s| s.chars().count() > cap) {
            let shortened = trim(s, cap);
            e["summary"] = json!(shortened);
            e["summary_truncated"] = json!(true);
            if e.get("schema_valid").is_some() {
                e["schema_valid"] = json!(false);
                e["schema_note"] = json!("Truncated output cannot retain validation.");
            }
        }
    }
}
pub fn finalize_child_results(
    results: &[Value],
    schemas: &[Value],
    access: Visibility,
    share: Option<usize>,
    ceiling: usize,
    scrub: &Scrub<'_>,
) -> Vec<Value> {
    if !access.status {
        return vec![];
    }
    let mut out = Vec::new();
    for r in results {
        let Some(i) = r["task_index"]
            .as_u64()
            .and_then(|x| usize::try_from(x).ok())
        else {
            continue;
        };
        let status = r["status"]
            .as_str()
            .filter(|s| {
                matches!(
                    *s,
                    "ok" | "success" | "completed" | "error" | "failed" | "timeout" | "cancelled"
                )
            })
            .unwrap_or("unknown");
        let mut e = json!({"task_index":i,"duration_seconds":r["duration_seconds"].as_f64(),"status":status});
        if access.text {
            for k in ["summary", "error", "exit_reason", "schema_valid"] {
                if let Some(v) = r.get(k) {
                    e[k] = v.clone();
                }
            }
        }
        let schema = schemas.get(i).filter(|v| v.is_object() && access.text);
        if schema.is_some() {
            e["schema_valid"] = json!(false);
        }
        let mut cleaned = redact_child_result(&e, schema, scrub);
        if cleaned.is_object() && access.tools && access.text {
            cleaned["output_tail"] = json!(extract_output_tail(r, access, scrub));
        }
        out.push(cleaned);
    }
    out.sort_by_key(|v| v["task_index"].as_u64());
    apply_summary_budget(&mut out, share, ceiling);
    out
}

crate::native::inputs::fields! {
    Msg {
        content || "",
        role,
        tool_call_id || "",
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        duration_seconds || 0,
        status,
        task_index,
        tool_trace,
    }
    Item {
        input_summary,
        status || "unknown",
        text,
        tool || "unknown",
    }
    Result {
        messages,
    }
}

pub const SUMMARY_HEADROOM_FRACTION: f64 = 0.5;
pub const MIN_SUMMARY_CHARS: usize = 2000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        error,
        status || "",
    }
    Summary {
        targets,
    }
}

crate::native::inputs::required! {
    Entry {
        summary,
    }
    Item {
        text,
    }
    Tc {
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        schema_valid ["schema_valid"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    LastUsage {
        prompt_tokens,
    }
    Tc {
        function || {},
        id,
    }
}

crate::native::inputs::edits! {
    Entry {
        pop_child_role remove ["_child_role"] => null,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_summary ["summary"],
        set_summary_full_path ["summary_full_path"],
        set_summary_truncated ["summary_truncated"] => true,
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_assistant ["role"] eq => "assistant",
        role_is_not_tool ["role"] ne => "tool",
    }
}

crate::native::inputs::normalized! {
    Item {
        status_lower ["status"] lower true true => "unknown",
    }
    Parsed {
        status_strip_lower ["status"] trim_lower true true => "",
    }
}
