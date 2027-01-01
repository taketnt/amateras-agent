//! Evaluate mutes at receipt time so delayed batches keep their original policy.
use crate::utils::files::{atomic_json_write, read_json_or_empty};
use serde_json::{json, Value};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};
static WRITE: Mutex<()> = Mutex::new(());
pub struct ChatMutes(PathBuf);
fn end(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or(f64::INFINITY)
}
fn intervals(v: &Value) -> Vec<Value> {
    v["intervals"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r.as_array().is_some_and(|a| a.len() == 2) && r[0].as_f64().is_some())
        .cloned()
        .collect()
}
fn live(row: &Value, at: f64) -> bool {
    row[0].as_f64().is_some_and(|t| t <= at) && at < end(&row[1])
}
impl ChatMutes {
    pub fn new(home: &Path) -> Self {
        Self(home.join(".chat_mutes.json"))
    }
    pub fn any_mutes(&self) -> bool {
        read_json_or_empty(&self.0).values().any(Value::is_object)
    }
    pub fn is_muted(&self, key: &str, at: f64) -> bool {
        read_json_or_empty(&self.0)
            .get(key)
            .is_some_and(|v| intervals(v).iter().any(|r| live(r, at)))
    }
    pub fn event_muted(
        &self,
        key: &str,
        received: f64,
        internal: bool,
        exempt: bool,
        command: bool,
    ) -> bool {
        !internal && !exempt && !command && self.is_muted(key, received)
    }
    fn update(
        &self,
        key: &str,
        at: f64,
        until: Option<f64>,
        clear: bool,
    ) -> io::Result<Option<Value>> {
        if !at.is_finite() || until.is_some_and(|t| !t.is_finite() || t < at) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let _guard = WRITE.lock().unwrap();
        let mut data = read_json_or_empty(&self.0);
        let mut rows = intervals(&data.remove(key).unwrap_or_default());
        let start = if let Some(r) = rows.iter_mut().find(|r| live(r, at)) {
            r[1] = json!(until);
            r[0].clone()
        } else if clear {
            return Ok(None);
        } else {
            rows.push(json!([at, until]));
            json!(at)
        };
        data.insert(key.to_owned(), json!({"intervals":rows}));
        data.retain(|_, v| {
            let mut kept = intervals(v);
            kept.retain(|r| end(&r[1]) > at - 600.0);
            *v = json!({"intervals":kept});
            !kept.is_empty()
        });
        atomic_json_write(&self.0, &Value::Object(data))?;
        Ok(Some(json!({"muted_at":start,"expires_at":until})))
    }
    pub fn set_chat_mute(&self, key: &str, duration: Option<f64>, at: f64) -> io::Result<Value> {
        self.update(key, at, duration.map(|s| at + s), false)?
            .ok_or_else(|| io::ErrorKind::InvalidInput.into())
    }
    pub fn clear_chat_mute(&self, key: &str, at: f64) -> io::Result<bool> {
        Ok(self.update(key, at, Some(at), true)?.is_some())
    }
}
pub fn parse_mute_duration(arg: &str) -> (bool, Option<f64>) {
    let arg = arg.trim().to_ascii_lowercase();
    if matches!(arg.as_str(), "" | "on") {
        return (true, None);
    }
    let n = arg.bytes().take_while(u8::is_ascii_digit).count();
    let unit = match arg[n..].trim_start() {
        "" | "m" | "min" | "mins" | "minute" | "minutes" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
        "d" | "day" | "days" => 86400,
        _ => return (false, None),
    };
    let seconds = arg[..n]
        .parse::<u64>()
        .ok()
        .and_then(|v| v.checked_mul(unit))
        .filter(|v| *v > 0);
    (seconds.is_some(), seconds.map(|s| s as f64))
}
pub fn format_remaining(entry: &Value, now: f64) -> String {
    let Some(t) = entry["expires_at"].as_f64() else {
        return String::new();
    };
    let s = (t - now).ceil() as u64;
    if s >= 86400 {
        format!("{}d {}h", s / 86400, s % 86400 / 3600)
    } else if s >= 3600 {
        format!("{}h {}m", s / 3600, s % 3600 / 60)
    } else {
        format!("{}m", (s / 60).max(1))
    }
}

crate::native::patterns::compiled!(
    DURATION_PATTERN,
    r#"(?i)\A(?:^(\d+)\s*(m|min|mins|minutes?|h|hr|hrs|hours?|d|days?)?$)"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        expires_at,
        intervals,
    }
}

pub const CLOSED_RETENTION_S: f64 = 600.0;
