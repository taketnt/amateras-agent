//! Slack slash payloads passed by the host after transport authentication.
use serde_json::Value;
use std::collections::HashMap;

/// Native commands preserve the exact argument text. The host supplies the command registry.
pub fn slash_command_text(command: &Value, subcommands: &HashMap<String, String>) -> String {
    let name = command["command"]
        .as_str()
        .unwrap_or_default()
        .trim_start_matches('/')
        .trim();
    let raw = command["text"].as_str().unwrap_or_default();
    if !matches!(name, "" | "hermes" | "amateras") {
        return if raw.is_empty() {
            format!("/{name}")
        } else {
            format!("/{name} {raw}")
        };
    }
    let text = raw.trim();
    let Some(first) = text.split_whitespace().next() else {
        return "/help".into();
    };
    let mapped = match first {
        "compact" => "/compress",
        _ => match subcommands.get(first) {
            Some(target) => target.as_str(),
            None => return text.to_owned(),
        },
    };
    let rest = text[first.len()..].trim();
    if rest.is_empty() {
        mapped.to_owned()
    } else {
        format!("{mapped} {rest}")
    }
}

pub fn slash_thread_id(command: &Value) -> Option<String> {
    for key in ["thread_ts", "message_ts"] {
        for source in [command, &command["message"], &command["container"]] {
            match &source[key] {
                Value::String(ts) if !ts.is_empty() => return Some(ts.clone()),
                Value::Number(ts) if ts.as_f64() != Some(0.0) => return Some(ts.to_string()),
                _ => {}
            }
        }
    }
    None
}
