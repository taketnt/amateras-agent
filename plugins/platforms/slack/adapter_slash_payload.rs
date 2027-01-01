//! Slack slash payloads passed by the host after transport authentication.
use crate::utils::text::whitespace;
use serde_json::Value;
use std::collections::HashMap;

/// Decode with built-in commands only. Hosts with plugins or gates can pass their own map below.
pub fn builtin_slash_command_text(command: &Value) -> String {
    use crate::hermes_cli::{commands::COMMAND_REGISTRY, commands_platforms::slack_subcommand_map};
    slash_command_text(
        command,
        &slack_subcommand_map(COMMAND_REGISTRY, &[], &[], &[]),
    )
}

/// Native commands preserve the exact argument text. The host supplies the command registry.
pub fn slash_command_text(command: &Value, subcommands: &HashMap<String, String>) -> String {
    let name = command["command"]
        .as_str()
        .unwrap_or_default()
        .trim_start_matches('/')
        .trim_matches(whitespace);
    let raw = command["text"].as_str().unwrap_or_default();
    if !matches!(name, "" | "hermes" | "amateras") {
        return if raw.is_empty() {
            format!("/{name}")
        } else {
            format!("/{name} {raw}")
        };
    }
    let text = raw.trim_matches(whitespace);
    let Some(first) = text.split(whitespace).find(|s| !s.is_empty()) else {
        return "/help".into();
    };
    let mapped = match first {
        "compact" => "/compress",
        _ => match subcommands.get(first) {
            Some(target) => target.as_str(),
            None => return text.to_owned(),
        },
    };
    let rest = text[first.len()..].trim_matches(whitespace);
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

crate::native::inputs::fields! {
    @module option_inputs;
    Command {
        command || "",
        text || "",
    }
}

crate::native::inputs::assign! {
    SubcommandMap {
        set_compact ["compact"],
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn slash_spacing() {
        assert_eq!(
            builtin_slash_command_text(&serde_json::json!({"command":"/amateras","text":"help"})),
            "/help"
        );
        let map = HashMap::from([("model".into(), "/model".into())]);
        for (command, expected) in [
            ("/hermes", "/model a  b"),
            ("/model", "/model  model\u{1c}a  b "),
        ] {
            assert_eq!(
                slash_command_text(
                    &serde_json::json!({"command":command,"text":" model\u{1c}a  b "}),
                    &map
                ),
                expected
            );
        }
    }
}
