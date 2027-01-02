//! Retain a startup failure only for callers that requested that start.
use crate::utils::files::atomic_json_write;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartRefusal {
    pub reason_code: String,
    pub detail: String,
}

fn record_path(home: &Path) -> PathBuf {
    home.join("logs").join("gateway-start-refusal.json")
}

fn now() -> Option<f64> {
    Some(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?
            .as_secs_f64(),
    )
}

pub fn record_start_refusal(home: &Path, reason_code: &str, detail: &str) {
    let Some(at) = now() else { return };
    let record = json!({"at": at, "reason_code": reason_code, "detail": detail});
    if fs::create_dir_all(home.join("logs")).is_ok() {
        let _ = atomic_json_write(&record_path(home), &record);
    }
}

fn parse(text: &str, asked_at: f64, current: f64) -> Option<StartRefusal> {
    let record: Value = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()?;
    // Python's bool is an int: `true` reads as 1.
    let at = match &record["at"] {
        Value::Bool(b) => f64::from(u8::from(*b)),
        other => other.as_f64()?,
    };
    if !(asked_at..=current).contains(&at) {
        return None;
    }
    Some(StartRefusal {
        reason_code: record["reason_code"].as_str()?.into(),
        detail: record["detail"].as_str()?.into(),
    })
}

pub fn start_refusal_since(home: &Path, asked_at: f64) -> Option<StartRefusal> {
    let text = fs::read_to_string(record_path(home)).ok()?;
    parse(&text, asked_at, now()?)
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    StartRefusal {
        reason_code,
        detail,
    }
}

crate::native::inputs::required! {
    Record {
        at,
        detail,
        reason_code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_are_bounded_on_both_sides() {
        let record = "\u{feff}{\"at\":5,\"reason_code\":\"busy\",\"detail\":\"locked\"}";
        assert_eq!(parse(record, 5.0, 5.0).unwrap().reason_code, "busy");
        assert!(parse(record, 5.1, 6.0).is_none());
        assert!(parse(record, 3.0, 4.9).is_none());
        assert!(parse("{}", 0.0, 6.0).is_none());
        assert!(parse("bad", 0.0, 6.0).is_none());
        // utf-8-sig removes one BOM, and a bool `at` is the int 1.
        assert!(parse(&format!("\u{feff}{record}"), 0.0, 6.0).is_none());
        let flag = "{\"at\":true,\"reason_code\":\"r\",\"detail\":\"d\"}";
        assert!(parse(flag, 0.5, 6.0).is_some() && parse(flag, 1.5, 6.0).is_none());
        assert!(parse(
            "{\"at\":NaN,\"reason_code\":\"r\",\"detail\":\"d\"}",
            0.0,
            6.0
        )
        .is_none());
    }
}
