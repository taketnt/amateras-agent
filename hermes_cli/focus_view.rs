//! Display-only focus view and hidden tool-line accounting.
use serde_json::Value;

pub const FOCUS_CONFIG_KEY: &str = "display.focus_view";
pub const FOCUS_TOOL_PROGRESS_MODE: &str = "off";
pub const TOOL_PROGRESS_VISIBLE_MODES: &[&str] = &["new", "all", "verbose"];
pub const TOOL_PROGRESS_MODES: &[&str] = &["off", "new", "all", "verbose"];
pub const FOCUS_STATUSBAR_LABEL: &str = "◉ focus";

pub fn normalize_tool_progress_mode(mode: &Value, default: &str) -> String {
    match mode {
        Value::Bool(false) => "off".into(),
        Value::Bool(true) => "all".into(),
        Value::String(text) => {
            let mode = text
                .trim_matches(super::input_sanitize::whitespace)
                .to_ascii_lowercase();
            if mode == "log" || TOOL_PROGRESS_MODES.contains(&mode.as_str()) {
                mode
            } else {
                default.into()
            }
        }
        _ => default.into(),
    }
}

pub fn resolve_focus_arg(arg: &str, current: bool) -> (&'static str, Option<bool>) {
    match arg
        .trim_matches(super::input_sanitize::whitespace)
        .to_ascii_lowercase()
        .as_str()
    {
        "" | "toggle" => ("set", Some(!current)),
        "status" | "show" | "?" => ("status", None),
        "on" | "enable" | "enabled" | "true" | "yes" | "1" => ("set", Some(true)),
        "off" | "disable" | "disabled" | "false" | "no" | "0" => ("set", Some(false)),
        _ => ("usage", None),
    }
}

pub fn would_display_tool_line(
    mode: &Value,
    function_name: &str,
    last_tool_name: Option<&str>,
) -> bool {
    let normalized = normalize_tool_progress_mode(mode, "all");
    !function_name.is_empty()
        && TOOL_PROGRESS_VISIBLE_MODES.contains(&normalized.as_str())
        && !(normalized == "new" && Some(function_name) == last_tool_name)
}

pub fn format_hidden_line(count: i64) -> Option<String> {
    (count > 0).then(|| {
        let item = if count == 1 {
            "tool line"
        } else {
            "tool lines"
        };
        format!("⋯ {count} {item} hidden · /verbose focus off to show")
    })
}

pub fn focus_statusbar_segment(enabled: bool) -> &'static str {
    if enabled {
        FOCUS_STATUSBAR_LABEL
    } else {
        ""
    }
}

pub fn format_focus_status(enabled: bool, configured_mode: &Value) -> String {
    let mode = normalize_tool_progress_mode(configured_mode, "all").to_ascii_uppercase();
    if enabled {
        format!("Focus view: ON — only your prompt and the final response.\n  /verbose focus off restores tool progress: {mode}")
    } else {
        format!("Focus view: OFF — tool progress: {mode}")
    }
}

pub fn format_focus_toggle_message(enabled: bool, configured_mode: &Value) -> String {
    if enabled {
        "Focus view enabled — just your prompt and the final response".into()
    } else {
        let mode = normalize_tool_progress_mode(configured_mode, "all").to_ascii_uppercase();
        format!("Focus view disabled — tool progress: {mode}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn counts_only_lines_that_would_have_been_visible() {
        assert!(!would_display_tool_line(
            &json!(" NEW "),
            "read",
            Some("read")
        ));
        assert!(!would_display_tool_line(&json!("log"), "read", None));
        assert!(!would_display_tool_line(&json!(false), "read", None));
        assert!(would_display_tool_line(&json!(true), "read", Some("read")));
        assert!(format_hidden_line(0).is_none());
        assert!(format_hidden_line(1)
            .unwrap()
            .contains("1 tool line hidden"));
    }

    #[test]
    fn focus_args_and_restored_mode() {
        assert_eq!(resolve_focus_arg("", true), ("set", Some(false)));
        assert_eq!(resolve_focus_arg(" YES ", true), ("set", Some(true)));
        assert_eq!(resolve_focus_arg("?", false), ("status", None));
        assert_eq!(resolve_focus_arg("bad", false), ("usage", None));
        assert!(format_focus_status(true, &json!("new")).ends_with("NEW"));
        assert!(focus_statusbar_segment(false).is_empty());
    }
}

#[test]
fn focus_accepts_record_separators_and_restores_configured_mode() {
    assert_eq!(
        resolve_focus_arg("\u{1c}enabled\u{1f}", false),
        ("set", Some(true))
    );
    assert_eq!(
        format_focus_toggle_message(false, &Value::from("\u{1f}new")),
        "Focus view disabled — tool progress: NEW"
    );
    assert!(!would_display_tool_line(
        &Value::from("new"),
        "read",
        Some("read")
    ));
    assert_eq!(
        format_hidden_line(2).unwrap(),
        "⋯ 2 tool lines hidden · /verbose focus off to show"
    );
}
