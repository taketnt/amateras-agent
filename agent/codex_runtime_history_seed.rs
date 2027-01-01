//! Render previously approved, redacted transcript rows for a fresh CLI thread.
use serde_json::Value;
pub const MAX_HISTORY_SEED_CHARS: usize = 32_000;
pub const TOOL_RESULT_PREVIEW_CHARS: usize = 400;
const HEADER:&str="Prior conversation from this Amateras session (the thread you are continuing was started fresh; treat these turns as already having happened):";
pub fn text_of(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_string();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().or_else(|| p["text"].as_str()))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
fn render_row(row: &Value) -> String {
    let content = text_of(&row["content"]);
    let s = content.trim();
    match row["role"].as_str() {
        Some("user") if !s.is_empty() => format!("[USER]\n{s}"),
        Some("assistant") => {
            let mut lines = Vec::new();
            if !s.is_empty() {
                lines.push(format!("[ASSISTANT]\n{s}"))
            }
            let calls = row["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["function"]["name"].as_str())
                .filter(|n| !n.is_empty())
                .collect::<Vec<_>>();
            if !calls.is_empty() {
                lines.push(format!("[ASSISTANT called tools: {}]", calls.join(", ")))
            }
            lines.join("\n")
        }
        Some("tool") if !s.is_empty() => {
            let mut chars = s.chars();
            let preview: String = chars.by_ref().take(TOOL_RESULT_PREVIEW_CHARS).collect();
            let suffix = if chars.next().is_some() { " …" } else { "" };
            format!("[TOOL RESULT]\n{preview}{suffix}")
        }
        _ => String::new(),
    }
}
pub fn render_history_seed(messages: &[Value]) -> String {
    let rows = match messages.split_last() {
        Some((last, prior)) if last["role"] == "user" => prior,
        _ => messages,
    };
    let mut body = rows
        .iter()
        .map(render_row)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    if body.is_empty() {
        return body;
    }
    let n = body.chars().count();
    if n > MAX_HISTORY_SEED_CHARS {
        let tail: String = body.chars().skip(n - MAX_HISTORY_SEED_CHARS).collect();
        body = format!("[… earlier turns omitted …]\n\n{tail}")
    }
    format!("{HEADER}\n\n{body}")
}

crate::native::inputs::fields! {
    Msg {
        content,
        role,
        tool_calls,
    }
}

crate::native::inputs::normalized! {
    Msg {
        content_strip ["content"] trim false false,
    }
}
