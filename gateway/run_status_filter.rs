//! Restrict session-specific compression diagnostics to private conversations.
use super::warning_notifications::Notice;
use serde_json::Value;
const DM_ONLY:[&str;2]=["⚠ Automatic summaries keep refilling: the last {strikes} each left ~{floor:,} of {threshold:,} tokens in use (system prompt, tools and recent turns kept verbatim), and context crossed the threshold again within {calls} call(s). Pausing automatic summaries; overflow recovery still runs. Run /compress <topic> for a narrower summary, or /new for a fresh handoff.","⚠ Context is over the compression threshold (~{tokens:,} tokens >= {threshold:,}) but compression is currently blocked ({reason}). The model may stop responding. Run /new to start a fresh session or /compress to retry immediately."];
pub fn status_chat_type(source: &Value) -> &str {
    if source["shared_session"] == true {
        "group"
    } else {
        source["chat_type"].as_str().unwrap_or_default()
    }
}
pub fn is_terminal_failure_status(notice: &Notice<'_>) -> bool {
    matches!(notice, Notice::TerminalFailureText(_))
}
fn canonical_count(raw: &str) -> bool {
    if raw == "0" {
        return true;
    }
    let mut parts = raw.split(',');
    let first = parts.next().unwrap_or_default();
    (1..=3).contains(&first.len())
        && !first.starts_with('0')
        && first.bytes().all(|c| c.is_ascii_digit())
        && parts.all(|s| s.len() == 3 && s.bytes().all(|c| c.is_ascii_digit()))
}
fn matches_template(mut message: &str, mut template: &str) -> bool {
    while let Some((prefix, rest)) = template.split_once('{') {
        let Some(value) = message.strip_prefix(prefix) else {
            return false;
        };
        let Some((field, tail)) = rest.split_once('}') else {
            return false;
        };
        if field == "reason" {
            return value.strip_suffix(tail).is_some_and(|s| !s.is_empty());
        }
        let end = value
            .find(|c: char| !c.is_ascii_digit() && c != ',')
            .unwrap_or(value.len());
        if !canonical_count(&value[..end]) {
            return false;
        }
        message = &value[end..];
        template = tail;
    }
    message == template
}
pub fn hidden_outside_dm(chat_type: &str, message: &str) -> bool {
    !matches!(
        chat_type.trim().to_ascii_lowercase().as_str(),
        "dm" | "private" | "direct" | ""
    ) && DM_ONLY.iter().any(|t| matches_template(message, t))
}
