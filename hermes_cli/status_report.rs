//! Shared session status projection. The host supplies local timezone offsets for each instant.
use crate::cron::jobs_time::utc_iso;
use serde_json::{json, Value};

pub const UNKNOWN_MODEL: &str = "(unknown)";
pub const UNKNOWN_PROVIDER: &str = "unknown";
pub const STATUS_LABELS: &[(&str, &str)] = &[
    ("session_id", "Session ID"),
    ("path", "Path"),
    ("title", "Title"),
    ("model", "Model"),
    ("created", "Created"),
    ("last_activity", "Last Activity"),
    ("tokens", "Tokens"),
    ("agent_running", "Agent Running"),
];

pub fn timestamp_or(value: &Value, fallback: Option<f64>) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|v| (*v != 0.0 || value.is_string()) && !utc_iso(*v).is_empty())
        .or(fallback)
}

pub fn session_timestamps(meta: &Value, fallback: f64) -> (f64, f64) {
    let created = timestamp_or(&meta["started_at"], None).unwrap_or(fallback);
    let updated = ["updated_at", "last_updated_at", "last_activity_at"]
        .iter()
        .find_map(|&k| timestamp_or(&meta[k], None))
        .unwrap_or(created);
    (created, updated)
}

fn format_tokens(n: u64) -> String {
    let s = n.to_string();
    let mut result = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            result.push(',');
        }
        result.push(c);
    }
    result
}

pub fn build_status_fields(
    session_id: &str,
    agent: &Value,
    meta: &Value,
    surface: &Value,
    home: &str,
    now: f64,
    local_offset: impl Fn(f64) -> i32,
) -> Value {
    let fallback = timestamp_or(&surface["created_fallback"], Some(now)).unwrap_or(now);
    let (created, updated) = session_timestamps(meta, fallback);
    let stamp = |key: &str, default: f64| {
        let ts = timestamp_or(&surface[key], None).unwrap_or(default);
        utc_iso(ts + f64::from(local_offset(ts)))
            .get(..16)
            .unwrap_or("")
            .replace('T', " ")
    };
    let route = |key: &str| {
        agent[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| surface[key].as_str())
            .unwrap_or("")
            .to_owned()
    };
    let title = surface["title"]
        .as_str()
        .or_else(|| meta["title"].as_str())
        .unwrap_or("")
        .trim();
    let tokens = surface["tokens"]
        .as_u64()
        .or_else(|| agent["session_total_tokens"].as_u64())
        .unwrap_or(0);
    json!({"session_id":session_id,"path":home,"title":title,"model":route("model"),
        "provider":route("provider"),"created":stamp("created",created),"last_activity":stamp("last_activity",updated),
        "tokens":format_tokens(tokens),"agent_running":surface["agent_running"]==true})
}

pub fn status_lines(fields: &Value, keys: &[&str]) -> Vec<String> {
    let value = |key: &str| fields[key].as_str().unwrap_or("");
    let mut out = Vec::new();
    for &key in keys {
        let Some(&(_, label)) = STATUS_LABELS.iter().find(|(k, _)| *k == key) else {
            continue;
        };
        let text = match key {
            "title" if value(key).is_empty() => continue,
            "model" => {
                let model = if value("model").is_empty() {
                    UNKNOWN_MODEL
                } else {
                    value("model")
                };
                let provider = if value("provider").is_empty() {
                    UNKNOWN_PROVIDER
                } else {
                    value("provider")
                };
                format!("{model} ({provider})")
            }
            "agent_running" => {
                if fields[key] == true {
                    "Yes".to_owned()
                } else {
                    "No".to_owned()
                }
            }
            _ => value(key).to_owned(),
        };
        out.push(format!("{label}: {text}"));
    }
    out
}

pub fn status_sections(egress: Option<&str>) -> Vec<String> {
    match egress.filter(|s| !s.is_empty()) {
        Some(text) => std::iter::once(String::new())
            .chain(text.lines().map(str::to_owned))
            .collect(),
        None => vec![],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        started_at,
        title,
    }
}

crate::native::inputs::required! {
    Fields {
        model,
        provider,
    }
    Policy {
        show_in_status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_priority_and_empty_title() {
        let meta = json!({"started_at":60,"updated_at":"nan","last_activity_at":"120"});
        let f = build_status_fields(
            "a",
            &json!({"session_total_tokens":12004}),
            &meta,
            &Value::Null,
            "/home",
            0.0,
            |_| 3600,
        );
        assert_eq!(f["last_activity"], "1970-01-01 01:02");
        assert_eq!(
            status_lines(&f, &["title", "tokens", "model"]),
            ["Tokens: 12,004", "Model: (unknown) (unknown)"]
        );
    }
}
