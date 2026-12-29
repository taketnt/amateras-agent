//! Session timestamps use epoch seconds, not milliseconds.
use crate::cron::jobs_time::{now_epoch, schedule_wall, utc_iso};
use serde_json::Value;

pub const EPOCH_MIN: f64 = 0.0;
pub const EPOCH_MAX: f64 = 4_200_000_000.0;

pub fn coerce_epoch(value: &Value) -> Option<f64> {
    let ts = match value {
        Value::String(text) => text.trim().parse().ok()?,
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        _ => value.as_f64()?,
    };
    (EPOCH_MIN..=EPOCH_MAX).contains(&ts).then_some(ts)
}

pub fn relative_time(value: &Value) -> String {
    relative_time_at(value, now_epoch(), None)
}

pub fn relative_time_at(value: &Value, now: f64, zone: Option<&str>) -> String {
    let Some(ts) = coerce_epoch(value) else {
        return "?".into();
    };
    if ts == 0.0 && !value.is_string() {
        return "?".into();
    }
    let elapsed = now - ts;
    if elapsed < 60.0 {
        "just now".into()
    } else if elapsed < 3600.0 {
        format!("{}m ago", (elapsed / 60.0) as u32)
    } else if elapsed < 86400.0 {
        format!("{}h ago", (elapsed / 3600.0) as u32)
    } else if elapsed < 172800.0 {
        "yesterday".into()
    } else if elapsed < 604800.0 {
        format!("{}d ago", (elapsed / 86400.0) as u32)
    } else {
        utc_iso(schedule_wall(ts, zone).unwrap_or(ts))
            .get(..10)
            .unwrap_or("?")
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn corrupt_and_boundary_values() {
        for bad in [json!(-1), json!("NaN"), json!(4200000001_u64)] {
            assert_eq!(coerce_epoch(&bad), None);
        }
        assert_eq!(relative_time_at(&json!("10"), 70.0, None), "1m ago");
        assert_eq!(relative_time_at(&json!(10), 86410.0, None), "yesterday");
        assert_eq!(relative_time_at(&json!(0), 12.0, None), "?");
    }
}
