//! Restrict session-specific compression diagnostics to private conversations.
use super::warning_notifications::Notice;
use serde_json::Value;
const DM_ONLY:[&str;2]=["⚠ Automatic summaries keep refilling: the last {strikes} each left ~{floor:,} of {threshold:,} tokens in use (system prompt, tools and recent turns kept verbatim), and context crossed the threshold again within {calls} call(s). Pausing automatic summaries; overflow recovery still runs. Run /compress <topic> for a narrower summary, or /new for a fresh handoff.","⚠ Context is over the compression threshold (~{tokens:,} tokens >= {threshold:,}) but compression is currently blocked ({reason}). The model may stop responding. Run /new to start a fresh session or /compress to retry immediately."];
pub fn status_chat_type(source: &Value) -> &str {
    if source["shared_session"] == true {
        "group"
    } else {
        let kind = &source["chat_type"];
        kind.as_str()
            .or_else(|| kind["value"].as_str())
            .unwrap_or_default()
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

/// Pattern consumed by the shared status scrubber when the final reply already
/// explains an empty response. This is separate from the DM-only full matches.
pub const EMPTY_LADDER_STATUS_PATTERN: &str = concat!(
    r"model\s+returning\s+empty\s+responses\s+[—-]+\s+switching\s+to\s+fallback",
    r"|repeatedly\s+returning\s+empty\s+content\s+[—-]+\s+skipping\s+further\s+retries"
);

/// Match the two ladder phrases inside a status line without a regex dependency.
pub fn empty_ladder_status(message: &str) -> bool {
    let words: Vec<_> = message.split_whitespace().collect();
    words.windows(8).any(|w| {
        let dash = w[4].chars().all(|c| c == '-' || c == '—');
        dash && ((w[0].ends_with("model")
            && w[1..4] == ["returning", "empty", "responses"]
            && w[5..7] == ["switching", "to"]
            && w[7].starts_with("fallback"))
            || (w[0].ends_with("repeatedly")
                && w[1..4] == ["returning", "empty", "content"]
                && w[5..7] == ["skipping", "further"]
                && w[7].starts_with("retries")))
    })
}

/// Escape the literal template segments and replace fields with numeric capture patterns.
pub fn status_template_to_regex(mut template: &str) -> String {
    let mut out = String::new();
    while !template.is_empty() {
        if let Some(rest) = template.strip_prefix('{') {
            if let Some((field, tail)) = rest.split_once('}') {
                if !field.contains('{') {
                    out.push_str(r"[\d,]+");
                    template = tail;
                    continue;
                }
            }
        }
        let Some(c) = template.chars().next() else {
            break;
        };
        if "()[]{}?*+-|^$\\.&~# \t\n\r\u{b}\u{c}".contains(c) {
            out.push('\\');
        }
        out.push(c);
        template = &template[c.len_utf8()..];
    }
    out
}

/// Accept only typed progress. An arbitrary diagnostic cannot opt itself into delivery.
pub fn compression_progress_for_surface(
    platform: &str,
    config: &Value,
    progress: crate::agent::conversation_compression::CompressionProgress,
) -> Option<String> {
    (super::run::matches_gateway_raw_text_platforms(&platform.trim().to_ascii_lowercase())
        || super::run::compression_progress_notices_enabled(config))
    .then(|| progress.render())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn overflow(tokens: &str, reason: &str) -> String {
        DM_ONLY[1]
            .replace("{tokens:,}", tokens)
            .replace("{threshold:,}", "1,000")
            .replace("{reason}", reason)
    }

    #[test]
    fn group_dm_is_shared_and_only_complete_warnings_are_hidden() {
        let warning = overflow("10,456", "busy\n(retry)");
        for kind in ["dm", " Private ", "DIRECT", ""] {
            assert!(!hidden_outside_dm(kind, &warning));
        }
        let source = json!({"chat_type":"dm","shared_session":true});
        assert!(hidden_outside_dm(status_chat_type(&source), &warning));
        assert_eq!(
            status_chat_type(&json!({"chat_type":{"value":"thread"}})),
            "thread"
        );
        for text in [
            format!("> {warning}"),
            format!("{warning}\n"),
            overflow("100", ""),
        ] {
            assert!(!hidden_outside_dm("thread", &text));
        }
    }

    #[test]
    fn counts_must_use_canonical_grouping() {
        for n in ["0", "9", "999", "1,000", "123,000,999"] {
            assert!(hidden_outside_dm("channel", &overflow(n, "busy")));
        }
        for n in [
            "", "00", "01", "1000", "0,001", "1,00", "1,000,", "-1", "1.1",
        ] {
            assert!(!hidden_outside_dm("group", &overflow(n, "busy")));
        }
        let refill = DM_ONLY[0]
            .replace("{strikes}", "2")
            .replace("{floor:,}", "1,000")
            .replace("{threshold:,}", "2,000")
            .replace("{calls}", "3");
        assert!(hidden_outside_dm("group", &refill));
        assert!(!hidden_outside_dm("dm", &refill));
    }

    #[test]
    fn terminal_categories_and_empty_ladder_are_distinct() {
        assert!(is_terminal_failure_status(&Notice::TerminalFailureText(
            "x"
        )));
        assert!(!is_terminal_failure_status(&Notice::DiagnosticText("x")));
        assert!(!is_terminal_failure_status(&Notice::Text("x")));
        assert!(empty_ladder_status(
            "model returning empty responses — switching to fallback..."
        ));
        assert!(empty_ladder_status(
            "⚠ repeatedly\treturning empty content -- skipping further retries"
        ));
        assert!(!empty_ladder_status(
            "model returning empty responses switching to fallback"
        ));
        assert_eq!(status_template_to_regex("({n:,})[]"), r"\([\d,]+\)\[\]");
    }
}
