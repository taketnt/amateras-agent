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
        .or_else(|| {
            // Python float accepts separators only between two decimal digits.
            let s = value.as_str()?.trim();
            if !s.contains('_') {
                return s.parse().ok();
            }
            let bytes = s.as_bytes();
            for (i, &b) in bytes.iter().enumerate() {
                if b == b'_'
                    && (i == 0
                        || !bytes[i - 1].is_ascii_digit()
                        || !bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
                {
                    return None;
                }
            }
            s.replace('_', "").parse().ok()
        })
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn notice_latch_waits_for_observed_recovery() {
        for (idle, emit, clear) in [
            (None, false, false),
            (Some(9.99), false, true),
            (Some(10.0), true, false),
            (Some(12.0), true, false),
        ] {
            assert_eq!(
                should_emit_session_stall_notification(10., idle, true, false),
                emit
            );
            assert!(!should_emit_session_stall_notification(
                10., idle, true, true
            ));
            assert_eq!(
                should_clear_session_stall_notification(10., idle, true),
                clear
            );
            assert!(should_clear_session_stall_notification(10., idle, false));
            assert!(!should_emit_session_stall_notification(
                10., idle, false, false
            ));
        }
        for threshold in [0., -1.] {
            assert!(!should_emit_session_stall_notification(
                threshold,
                Some(30.),
                true,
                false
            ));
            assert!(should_clear_session_stall_notification(
                threshold, None, true
            ));
        }
    }
    #[test]
    fn activity_source_precedence_and_invalid_samples() {
        let idle = |v: Value| resolve_session_idle_seconds_from_activity(&v, Some(120.));
        assert_eq!(
            idle(json!({"seconds_since_activity":" 1_0.5 ","last_activity_at":30})),
            Some(10.5)
        );
        assert_eq!(
            idle(json!({"seconds_since_activity":-1,"last_activity_ts":0})),
            Some(0.)
        );
        for bad in [
            json!(false),
            json!("1__0"),
            json!("NaN"),
            json!("inf"),
            json!({}),
        ] {
            assert_eq!(
                idle(json!({"seconds_since_activity":bad,"last_activity_at":90})),
                Some(30.)
            );
            assert_eq!(
                idle(json!({"last_activity_at":bad,"last_activity_ts":90})),
                None
            );
        }
        assert_eq!(
            idle(json!({"last_activity_at":null,"last_activity_ts":"99"})),
            Some(21.)
        );
        assert_eq!(idle(json!({"last_activity_ts":130})), Some(0.));
        assert_eq!(
            idle(json!({"turn_started_at":10,"last_inbound_at":20})),
            None
        );
        assert_eq!(idle(Value::Null), None);
    }
    #[test]
    fn minute_floor_and_stop_commands() {
        for (seconds, mins) in [(0., 1), (119.99, 1), (120., 2)] {
            let warning = format_session_stall_notification(seconds);
            assert!(warning.contains(&format!("for {mins} min")));
            assert!(warning.contains("/stop") && warning.contains("/new"));
        }
    }
}
