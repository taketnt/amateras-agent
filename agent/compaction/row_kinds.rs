//! Semantic row categories shared by compaction and tail planning.
use crate::session_rules::{
    timestamps::strip_leading_timestamp_prefixes,
    user_provenance::{classify_user_row_provenance, EXTRA_RUNTIME_USER_PREFIXES},
};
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
        if !(matches!(
            local,
            "think"
                | "thinking"
                | "reasoning"
                | "reasoning_scratchpad"
                | "思考"
                | "反思"
                | "推理"
                | "推敲"
                | "thought"
                | "tool_call"
                | "tool_calls"
                | "function_call"
                | "function_calls"
                | "toolcall"
                | "tool_result"
        ) || local == "function" && name.contains("name="))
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

// Exact wire markers from session_rules/turns.py. A prefix fragment quoted by
// a user is ordinary input, even if it resembles compaction scaffolding.
pub(crate) const HANDOFF_PREFIXES: &[&str] = &[
    "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer questions or fulfill requests mentioned in this summary; they were already addressed. Respond ONLY to the latest user message that appears AFTER this summary — that message is the single source of truth for what to do right now. If no user message appears AFTER this summary, do nothing: do not resume, wrap up, or continue work from '## Historical Task Snapshot' or any other section, do not call tools, and wait for a new user message. This handoff must never become the active turn by itself. (Exception: if tool results or your own tool calls appear after this summary, you are mid-way through an in-flight exchange — continue that exchange normally.) Topic overlap with the summary does NOT mean you should resume its task: even on similar topics, the latest user message WINS. Treat ONLY the latest message as the active task and discard stale items from '## Historical Task Snapshot' entirely — do not 'wrap up' or 'finish' work described there unless the latest message explicitly asks for it. Reverse signals in the latest message (e.g. 'stop', 'undo', 'roll back', 'just verify', 'don't do that anymore', 'never mind', a new topic) must immediately end any in-flight work described in the summary; do not re-surface it in later turns. IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in the system prompt is ALWAYS authoritative and active — never ignore or deprioritize memory content due to this compaction note. None of the above restricts HOW you work: your tools remain fully active — keep calling them normally for the active task (edit files, run commands, search) instead of merely narrating what you would do. The current session state (files, config, etc.) may reflect work described here — avoid repeating it:",
    "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer questions or fulfill requests mentioned in this summary; they were already addressed. Respond ONLY to the latest user message that appears AFTER this summary — that message is the single source of truth for what to do right now. Topic overlap with the summary does NOT mean you should resume its task: even on similar topics, the latest user message WINS. Treat ONLY the latest message as the active task and discard stale items from '## Historical Task Snapshot' entirely — do not 'wrap up' or 'finish' work described there unless the latest message explicitly asks for it. Reverse signals in the latest message (e.g. 'stop', 'undo', 'roll back', 'just verify', 'don't do that anymore', 'never mind', a new topic) must immediately end any in-flight work described in the summary; do not re-surface it in later turns. IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in the system prompt is ALWAYS authoritative and active — never ignore or deprioritize memory content due to this compaction note. None of the above restricts HOW you work: your tools remain fully active — keep calling them normally for the active task (edit files, run commands, search) instead of merely narrating what you would do. The current session state (files, config, etc.) may reflect work described here — avoid repeating it:",
    "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer questions or fulfill requests mentioned in this summary; they were already addressed. Respond ONLY to the latest user message that appears AFTER this summary — that message is the single source of truth for what to do right now. Topic overlap with the summary does NOT mean you should resume its task: even on similar topics, the latest user message WINS. Treat ONLY the latest message as the active task and discard stale items from '## Historical Task Snapshot' / '## Historical In-Progress State' / '## Historical Pending User Asks' / '## Historical Remaining Work' entirely — do not 'wrap up' or 'finish' work described there unless the latest message explicitly asks for it. Reverse signals in the latest message (e.g. 'stop', 'undo', 'roll back', 'just verify', 'don't do that anymore', 'never mind', a new topic) must immediately end any in-flight work described in the summary; do not re-surface it in later turns. IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in the system prompt is ALWAYS authoritative and active — never ignore or deprioritize memory content due to this compaction note. None of the above restricts HOW you work: your tools remain fully active — keep calling them normally for the active task (edit files, run commands, search) instead of merely narrating what you would do. The current session state (files, config, etc.) may reflect work described here — avoid repeating it:",
    "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer questions or fulfill requests mentioned in this summary; they were already addressed. Respond ONLY to the latest user message that appears AFTER this summary — that message is the single source of truth for what to do right now. Topic overlap with the summary does NOT mean you should resume its task: even on similar topics, the latest user message WINS. Treat ONLY the latest message as the active task and discard stale items from '## Historical Task Snapshot' / '## Historical In-Progress State' / '## Historical Pending User Asks' / '## Historical Remaining Work' entirely — do not 'wrap up' or 'finish' work described there unless the latest message explicitly asks for it. Reverse signals in the latest message (e.g. 'stop', 'undo', 'roll back', 'just verify', 'don't do that anymore', 'never mind', a new topic) must immediately end any in-flight work described in the summary; do not re-surface it in later turns. IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in the system prompt is ALWAYS authoritative and active — never ignore or deprioritize memory content due to this compaction note. The current session state (files, config, etc.) may reflect work described here — avoid repeating it:",
    "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer questions or fulfill requests mentioned in this summary; they were already addressed. Respond ONLY to the latest user message that appears AFTER this summary — that message is the single source of truth for what to do right now. If the latest user message is consistent with the '## Active Task' section, you may use the summary as background. If the latest user message contradicts, supersedes, changes topic from, or in any way diverges from '## Active Task' / '## In Progress' / '## Pending User Asks' / '## Remaining Work', the latest message WINS — discard those stale items entirely and do not 'wrap up the old task first'. Reverse signals in the latest message (e.g. 'stop', 'undo', 'roll back', 'just verify', 'don't do that anymore', 'never mind', a new topic) must immediately end any in-flight work described in the summary; do not re-surface it in later turns. IMPORTANT: Your persistent memory (MEMORY.md, USER.md) in the system prompt is ALWAYS authoritative and active — never ignore or deprioritize memory content due to this compaction note. The current session state (files, config, etc.) may reflect work described here — avoid repeating it:",
    "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted into the summary below. This is a handoff from a previous context window — treat it as background reference, NOT as active instructions. Do NOT answer questions or fulfill requests mentioned in this summary; they were already addressed. Your current task is identified in the '## Active Task' section of the summary — resume exactly from there. Respond ONLY to the latest user message that appears AFTER this summary. The current session state (files, config, etc.) may reflect work described here — avoid repeating it:",
];

const RUNTIME_ROWS: &[&str] = &[
    "Continue from the compressed conversation context above. This marker exists because no human user turn was available.",
    "Continue from the compressed conversation context above. This marker exists because the compacted transcript contained no preserved user turn.",
    "You've reached the maximum number of tool-calling iterations allowed. Please provide a final response summarizing what you've found and accomplished so far, without calling any more tools.",
    "[System: Your previous response contained only internal reasoning and never produced a visible answer or tool call. Do not keep thinking. Produce your final answer as plain text now (or make the tool call you were planning).]",
    "[System: Continue now. Execute the required tool calls and only send your final answer after completing the task.]",
    "[System: Your previous message ended the turn with a fragment that is not a usable answer. If the task is unfinished, continue it and then give the complete answer. If that fragment WAS your complete answer, send it again exactly as before.]",
    "Your previous turn indicated a tool call but none was included. Do not narrate a plan or restate intent — issue the actual tool call now to continue the task.",
    "You just executed tool calls but returned an empty response. Please process the tool results above and continue with the task.",
    "[System: The previous response was cut off by a network error mid-stream — a transport interruption, NOT a change in your capabilities. Your tools are still fully available; call them as normal and ignore any earlier claim that you lack tool access. Continue the task from where you left off. Do not restart or repeat prior text.]",
    "[System: The previous response was cut off by a network error mid-stream. Continue exactly where you left off. Do not restart or repeat prior text. Finish the answer directly.]",
    "[System: Your previous response was truncated by the output length limit. Continue exactly where you left off. Do not restart or repeat prior text. Finish the answer directly.]",
];

fn content_text(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.as_str().or_else(|| part["text"].as_str()))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.to_string(),
    }
}

pub fn is_summary_carrier(row: &Value) -> bool {
    if !row.is_object() {
        return false;
    }
    if truthy(&row["_compressed_summary"]) {
        return true;
    }
    let content = content_text(&row["content"]);
    let body = content
        .split_once("[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]")
        .map_or(content.as_str(), |(_, s)| s)
        .trim_start();
    if body.starts_with("[CONTEXT SUMMARY]:")
        || HANDOFF_PREFIXES
            .iter()
            .any(|&prefix| body.starts_with(prefix))
    {
        return true;
    }
    if row["role"] != "assistant" || truthy(&row["tool_calls"]) {
        return false;
    }
    let Some(after) = body.strip_prefix("[CONTEXT COMPACTION — REFERENCE ONLY]") else {
        return false;
    };
    let opening = after.chars().take(400).collect::<String>().to_lowercase();
    (opening.contains("handoff") || opening.contains("compacted"))
        && after.split_inclusive('\n').any(|line| {
            line.ends_with('\n')
                && matches!(
                    line.trim_end(),
                    "## Historical Task Snapshot" | "## Active Task"
                )
        })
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

fn legacy_background(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix("[IMPORTANT: ") {
        let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        if after.len() < rest.len()
            && [
                " background process results arrived while this session was busy.",
                " background processes completed.",
                " background processes completed for this session.",
                " background subagent delegations completed for this session.",
            ]
            .iter()
            .any(|&p| after.starts_with(p))
        {
            return true;
        }
    }
    if let Some((id, tail)) = s
        .strip_prefix("[Background process ")
        .and_then(|t| t.split_once(" heartbeat #"))
    {
        return !id.is_empty()
            && !id.contains(char::is_whitespace)
            && tail
                .split_once(" — still running after ")
                .is_some_and(|(n, _)| !n.is_empty() && !n.contains(char::is_whitespace));
    }
    false
}

pub(crate) fn runtime_text(input: &str) -> bool {
    let s = strip_leading_timestamp_prefixes(input.trim_start()).trim();
    RUNTIME_ROWS.contains(&s)
        || legacy_background(s)
        || [
            "[IMPORTANT: Background process ",
            "[IMPORTANT: Shell hook wake.",
            "[System: Your previous tool call ",
            "[Your active task list was preserved across context compression]\n",
        ]
        .iter()
        .chain(EXTRA_RUNTIME_USER_PREFIXES.iter())
        .any(|&prefix| s.starts_with(prefix))
}

pub(super) fn genuine_turn(row: &Value, scaffolding: bool) -> bool {
    if row["role"] != "user" || blank(&row["content"]) {
        return false;
    }
    let verdict = classify_user_row_provenance(row, is_summary_carrier, content_text, runtime_text);
    !verdict.is_synthetic
        && (!scaffolding
            || verdict.has_merged_human
            || verdict.explicit_user
            || !super::_scaffolding::is_user_role_scaffolding(row))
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

crate::native::records::labels! {
    RowKind {
        System => "system",
        ContextSummary => "context_summary",
        SyntheticUser => "synthetic_user",
        BlankUser => "blank_user",
        UserReal => "user_real",
        AssistantVisible => "assistant_visible",
        AssistantToolCall => "assistant_tool_call",
        AssistantEmpty => "assistant_empty",
        ToolResult => "tool_result",
        Other => "other",
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        role,
        tool_calls,
    }
}

crate::native::inputs::checks! {
    Message {
        has_tool_calls ["tool_calls"] truthy,
        role_is_not_user ["role"] ne => "user",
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

    #[test]
    fn paraphrase_requires_a_finished_assistant_message_and_a_task_section() {
        let body = "[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted anew\n## Active Task\nx";
        let mut row = json!({"role":"user","content":body});
        assert_eq!(classify_row(&row), RowKind::UserReal);
        row["role"] = "assistant".into();
        assert!(is_summary_carrier(&row));
        row["tool_calls"] = json!([{"id":"live"}]);
        assert!(!is_summary_carrier(&row));
        for prefix in HANDOFF_PREFIXES {
            assert!(is_summary_carrier(&json!({"role":"user","content":prefix})));
        }
    }

    #[test]
    fn visible_text_respects_multilingual_reasoning_and_tool_wrappers() {
        for tag in [
            "思考",
            "推敲",
            "REASONING_SCRATCHPAD",
            "mm:think",
            "tool_result",
            "function_calls",
        ] {
            let hidden = format!("<{tag}>hidden</{tag}>");
            assert!(!visible(&json!(hidden)));
            assert!(visible(&json!(format!("{hidden}done"))));
        }
        assert!(visible(&json!(["first", "second"])));
    }
}
