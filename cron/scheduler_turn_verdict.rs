pub const CRON_FAILURE_MARKER: &str = "[CRON_FAILURE]";
pub fn cron_failure_marker_error(text: &str) -> Option<String> {
    let normalized = text.replace("\r\n", "\n").replace(
        [
            '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}',
        ],
        "\n",
    );
    let (line, rest) = normalized.split_once('\n').unwrap_or((&normalized, ""));
    (line.trim_end() == CRON_FAILURE_MARKER).then(|| {
        match rest.trim() {
            "" => "Cron agent reported failure.",
            s => s,
        }
        .to_owned()
    })
}
pub fn refused_turn_error(
    result: &serde_json::Value,
    final_response: &str,
) -> Option<&'static str> {
    let attempted = result["tool_calls_attempted"].as_u64()?;
    (attempted>0&&result["tool_calls_refused"]==attempted&&cron_failure_marker_error(final_response).is_none()).then_some("Every tool call in this run was refused before it ran (by a plugin, guardrail, scope, terminal guard or approval policy); no work was done.")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_failure_takes_precedence() {
        let r = serde_json::json!({"tool_calls_attempted":2,"tool_calls_refused":2});
        assert!(refused_turn_error(&r, "ok").is_some());
        assert!(refused_turn_error(&r, "[CRON_FAILURE]\r\n denied").is_none());
        assert_eq!(
            cron_failure_marker_error("[CRON_FAILURE] \r\n denied").unwrap(),
            "denied"
        );
    }
}
