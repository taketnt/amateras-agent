//! Diagnostic messages retain their category across internal wake and rendering.
use super::display_config::DisplayConfig;
use serde_json::{json, Value};
pub enum Notice<'a> {
    Text(&'a str),
    DiagnosticText(&'a str),
    TerminalFailureText(&'a str),
}
pub fn is_warning_status(event_type: &str, message: &Notice<'_>) -> bool {
    event_type == "warn" || !matches!(message, Notice::Text(_))
}
pub fn is_diagnostic_notice(notice: &Value) -> bool {
    matches!(notice["level"].as_str(), Some("warn" | "error"))
}
pub fn diagnostic_metadata(event: &Value) -> Value {
    if event["internal"] == true && event["metadata"]["notification_category"] == "diagnostic" {
        json!({"notification_category":"diagnostic"})
    } else {
        json!({})
    }
}
pub fn warning_notifications_enabled(display: &DisplayConfig<'_>) -> bool {
    display.resolve_display_setting("suppress_warning_notifications", json!(false)) != true
}
pub fn diagnostic_turn_muted(metadata: &Value, display: &DisplayConfig<'_>) -> bool {
    metadata["notification_category"] == "diagnostic" && !warning_notifications_enabled(display)
}
pub fn diagnostic_wake_muted(event: &Value, display: &DisplayConfig<'_>) -> bool {
    event["_notification_reply_muted"]
        .as_bool()
        .unwrap_or_else(|| {
            event["internal"] == true && diagnostic_turn_muted(&event["metadata"], display)
        })
}
pub fn render_notification(
    render: impl FnOnce(),
    diagnostic: bool,
    display: &DisplayConfig<'_>,
) -> bool {
    if diagnostic && !warning_notifications_enabled(display) {
        return false;
    }
    render();
    true
}
pub async fn present_notification<F: std::future::Future<Output = ()>>(
    present: impl FnOnce() -> F,
    diagnostic: bool,
    display: &DisplayConfig<'_>,
) -> bool {
    if diagnostic && !warning_notifications_enabled(display) {
        return false;
    }
    present().await;
    true
}
