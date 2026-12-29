//! Semantic row categories shared by compaction and tail planning.
use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowKind {
    System,
    ContextSummary,
    SyntheticUser,
    BlankUser,
    UserReal,
    AssistantVisible,
    AssistantToolCall,
    AssistantEmpty,
    ToolResult,
    Other,
}

impl RowKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::ContextSummary => "context_summary",
            Self::SyntheticUser => "synthetic_user",
            Self::BlankUser => "blank_user",
            Self::UserReal => "user_real",
            Self::AssistantVisible => "assistant_visible",
            Self::AssistantToolCall => "assistant_tool_call",
            Self::AssistantEmpty => "assistant_empty",
            Self::ToolResult => "tool_result",
            Self::Other => "other",
        }
    }
}
impl std::fmt::Display for RowKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub(super) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn part_text(p: &Value) -> Option<&str> {
    if let Some(s) = p.as_str() {
        return Some(s);
    }
    let kind = p["type"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if matches!(
        kind.as_str(),
        "thinking"
            | "reasoning"
            | "redacted_thinking"
            | "image"
            | "image_url"
            | "input_image"
            | "audio"
            | "input_audio"
    ) {
        return None;
    }
    [
        "text",
        "content",
        "input_text",
        "output_text",
        "summary_text",
    ]
    .iter()
    .find_map(|&k| p[k].as_str())
}
fn text(content: &Value) -> String {
    if let Some(parts) = content.as_array() {
        parts
            .iter()
            .filter_map(part_text)
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        part_text(content).unwrap_or_default().to_owned()
    }
}

fn visible(content: &Value) -> bool {
    if !truthy(content) {
        return false;
    }
    let lower = text(content).to_ascii_lowercase();
    let mut rest = lower.trim();
    while !rest.is_empty() {
        let Some(tag) = rest.strip_prefix('<') else {
            return true;
        };
        let Some((name, after)) = tag.split_once('>') else {
            return true;
        };
        let head = name.split_whitespace().next().unwrap_or_default();
        let local = head
            .trim_start_matches('/')
            .rsplit(':')
            .next()
            .unwrap_or_default();
        if !matches!(
            local,
            "think"
                | "thinking"
                | "reasoning"
                | "analysis"
                | "thought"
                | "tool_call"
                | "tool_calls"
                | "function_call"
        ) && !(local == "function" && name.contains("name="))
        {
            return true;
        }
        if head.starts_with('/') {
            rest = after.trim_start();
            continue;
        }
        let close = format!("</{head}>");
        let Some((_, tail)) = after.split_once(close.as_str()) else {
            return false;
        };
        rest = tail.trim_start();
    }
    false
}

pub fn is_summary_carrier(row: &Value) -> bool {
    if !row.is_object() {
        return false;
    }
    if truthy(&row["_compressed_summary"]) {
        return true;
    }
    let content = text(&row["content"]);
    let body = content
        .split_once("[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]")
        .map_or(content.as_str(), |(_, s)| s)
        .trim_start();
    body.starts_with("[CONTEXT SUMMARY]:")
        || body.starts_with("[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted")
}

fn blank(c: &Value) -> bool {
    match c {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(parts) => parts.iter().all(|p| {
            p.as_str().is_some_and(|s| s.trim().is_empty())
                || (matches!(p["type"].as_str(), Some("text" | "input_text"))
                    && p["text"].as_str().is_some_and(|s| s.trim().is_empty()))
        }),
        _ => false,
    }
}

fn runtime_text(input: &str) -> bool {
    let mut s = input.trim();
    while let Some((prefix, tail)) = s.strip_prefix('[').and_then(|t| t.split_once(']')) {
        if prefix.len() < 5 || !prefix.as_bytes()[0].is_ascii_digit() || !prefix.contains(':') {
            break;
        }
        s = tail.trim_start();
    }
    [
        "[IMPORTANT: Background process ",
        "[IMPORTANT: Shell hook wake.",
        "[System: The active model for this chat has changed to ",
        "Cronjob Response: ",
        "[System note: the language server reported problems in files you edited this turn,",
        "Continue from the compressed conversation context above. This marker exists because ",
        "[Your active task list was preserved across context compression]\n",
        "You've reached the maximum number of iterations",
    ]
    .iter()
    .any(|&prefix| s.starts_with(prefix))
}

pub(super) fn genuine_turn(row: &Value, scaffolding: bool) -> bool {
    if row["role"] != "user" || is_summary_carrier(row) || blank(&row["content"]) {
        return false;
    }
    match row["display_metadata"]["presentation"].as_str() {
        Some("user") => return true,
        Some("notice") => return false,
        _ if crate::session_rules::display_kinds::is_machinery(row) => return false,
        _ => {}
    }
    let body = text(&row["content"]);
    if row.get("_merged_turn_spans").is_some_and(|v| v.is_array())
        && body
            .split("\n\n")
            .any(|s| !s.trim().is_empty() && !runtime_text(s))
    {
        return true;
    }
    if runtime_text(&body) {
        return false;
    }
    !scaffolding || !super::_scaffolding::is_user_role_scaffolding(row)
}

pub fn is_real_user_message(row: &Value) -> bool {
    genuine_turn(row, true)
        && match &row["content"] {
            Value::String(s) => !s.trim().is_empty(),
            Value::Array(a) => a.iter().any(|p| {
                ["text", "content"]
                    .iter()
                    .any(|&key| p[key].as_str().is_some_and(|s| !s.trim().is_empty()))
            }),
            _ => false,
        }
}

pub fn classify_row(row: &Value) -> RowKind {
    if is_summary_carrier(row) {
        return RowKind::ContextSummary;
    }
    match row["role"].as_str() {
        Some("system") => RowKind::System,
        Some("tool") => RowKind::ToolResult,
        Some("user") if blank(&row["content"]) => RowKind::BlankUser,
        Some("user") if genuine_turn(row, true) => RowKind::UserReal,
        Some("user") => RowKind::SyntheticUser,
        Some("assistant") if visible(&row["content"]) => RowKind::AssistantVisible,
        Some("assistant") if truthy(&row["tool_calls"]) => RowKind::AssistantToolCall,
        Some("assistant") => RowKind::AssistantEmpty,
        _ => RowKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn summary_and_provenance_win_over_roles() {
        assert_eq!(
            classify_row(&json!({"role":"system","_compressed_summary":true})),
            RowKind::ContextSummary
        );
        let mut u = json!({"role":"user","content":"Cronjob Response: ok"});
        assert_eq!(classify_row(&u), RowKind::SyntheticUser);
        u["display_metadata"] = json!({"presentation":"user"});
        assert!(is_real_user_message(&u));
        u["content"] = json!([{"type":"input_image"}]);
        assert_eq!(classify_row(&u), RowKind::UserReal);
        assert!(!is_real_user_message(&u));
    }
    #[test]
    fn reasoning_is_not_visible() {
        let mut a = json!({"role":"assistant","content":[{"type":"thinking","text":"hidden"}]});
        assert_eq!(classify_row(&a), RowKind::AssistantEmpty);
        a["tool_calls"] = json!([{"id":"a"}]);
        a["content"] = json!("<think>hidden</think>");
        assert_eq!(classify_row(&a), RowKind::AssistantToolCall);
        a["content"] = json!("<think>hidden</think>answer");
        assert_eq!(classify_row(&a), RowKind::AssistantVisible);
    }
}
