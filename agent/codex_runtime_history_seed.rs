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
    let s = content.trim_matches(crate::utils::text::whitespace);
    match row["role"].as_str() {
        Some("user") if !s.is_empty() => format!("[USER]\n{s}"),
        Some("assistant") => {
            let mut lines = Vec::new();
            if !s.is_empty() {
                lines.push(format!("[ASSISTANT]\n{s}"))
            }
            // Every dict call counts; only its truthy names are listed.
            let calls = row["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c.is_object())
                .map(|c| c["function"]["name"].as_str().unwrap_or_default())
                .collect::<Vec<_>>();
            if !calls.is_empty() {
                let names: Vec<_> = calls.into_iter().filter(|n| !n.is_empty()).collect();
                lines.push(format!("[ASSISTANT called tools: {}]", names.join(", ")))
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn prior_rows_render_newest_last() {
        let rows = [
            json!({"role": "system", "content": "prompt"}),
            json!({"role": "user", "content": "\x1chi\x1f"}),
            json!({"role": "assistant", "content": [{"text": "ok"}, "more"], "tool_calls": [{"function": {"name": ""}}]}),
            json!({"role": "tool", "content": "r".repeat(401)}),
            json!({"role": "user", "content": "current"}),
        ];
        let seed = render_history_seed(&rows);
        assert!(seed.starts_with(HEADER));
        assert!(seed.contains("[USER]\nhi\n\n[ASSISTANT]\nok\nmore\n[ASSISTANT called tools: ]"));
        assert!(seed.ends_with(&format!("[TOOL RESULT]\n{} …", "r".repeat(400))));
        assert!(!seed.contains("current") && !seed.contains("prompt"));
        assert_eq!(
            render_history_seed(&[json!({"role": "user", "content": "only"})]),
            ""
        );
    }
}
