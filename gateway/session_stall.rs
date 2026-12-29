//! Progress comes from the agent's activity snapshot. Missing observations keep the latch set.
use serde_json::Value;
pub fn should_emit_session_stall_notification(
    timeout_seconds: f64,
    idle_seconds: Option<f64>,
    has_pending_inbound: bool,
    already_notified: bool,
) -> bool {
    timeout_seconds > 0.0
        && has_pending_inbound
        && !already_notified
        && idle_seconds.is_some_and(|v| v >= timeout_seconds)
}
pub fn should_clear_session_stall_notification(
    timeout_seconds: f64,
    idle_seconds: Option<f64>,
    has_pending_inbound: bool,
) -> bool {
    !has_pending_inbound
        || timeout_seconds <= 0.0
        || idle_seconds.is_some_and(|v| v < timeout_seconds)
}
pub fn format_session_stall_notification(idle_seconds: f64) -> String {
    let mins = ((idle_seconds / 60.0).floor() as u64).max(1);
    format!("⚠️ I seem to be stuck (no activity for {mins} min). Send /stop to cancel the current task, or /new to start a fresh conversation.")
}
fn finite(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite())
}
pub fn resolve_session_idle_seconds_from_activity(
    activity: &Value,
    now: Option<f64>,
) -> Option<f64> {
    if let Some(idle) = finite(&activity["seconds_since_activity"]) {
        return Some(idle.max(0.0));
    }
    let time = activity
        .get("last_activity_at")
        .filter(|v| !v.is_null())
        .unwrap_or(&activity["last_activity_ts"]);
    let elapsed = now.unwrap_or_else(crate::cron::jobs_time::now_epoch) - finite(time)?;
    elapsed.is_finite().then_some(elapsed.max(0.0))
}
