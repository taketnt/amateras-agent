//! Match the upstream character budget before JSON escaping the shortened result.
use serde_json::{json, Value};
use std::fmt::Write;
pub const MAX_TOOL_EVENT_CHARS: usize = 64 * 1024;
fn ascii_json(v: &Value) -> String {
    let mut out = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for ch in v.to_string().chars() {
        if u32::from(ch) >= 127 {
            for unit in ch.encode_utf16(&mut [0u16; 2]) {
                let _ = write!(&mut out, "\\u{:04x}", *unit);
            }
        } else {
            out.push(ch);
            if !quoted && matches!(ch, ',' | ':') {
                out.push(' ');
            }
        }
        if escaped {
            escaped = false;
        } else if ch == '\\' && quoted {
            escaped = true;
        } else if ch == '"' {
            quoted = !quoted;
        }
    }
    out
}
pub fn bounded_args(args: &Value) -> Value {
    if ascii_json(args).len() <= MAX_TOOL_EVENT_CHARS {
        return args.clone();
    }
    let mut result = json!({});
    let mut remaining = MAX_TOOL_EVENT_CHARS / 2;
    for (key, v) in args.as_object().into_iter().flatten() {
        if remaining == 0 || result.as_object().is_some_and(|m| m.len() >= 64) {
            break;
        }
        let name: String = key.chars().take(256).collect();
        let text = v
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| ascii_json(v));
        let text: String = text.chars().take(remaining.min(4096)).collect();
        let used = ascii_json(&json!([name, text])).len();
        remaining = remaining.saturating_sub(used);
        result[name] = json!(text);
    }
    result
}
pub fn bounded_result(result: &Value, is_error: bool) -> String {
    let text = result
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| ascii_json(result));
    if text.chars().count() <= MAX_TOOL_EVENT_CHARS {
        return text;
    }
    // The budget refers to the original string, not its wire representation.
    let part: String = text.chars().take(MAX_TOOL_EVENT_CHARS / 2).collect();
    let key = if is_error { "error" } else { "output" };
    let mut out = json!({"truncated":true});
    out[key] = json!(part);
    ascii_json(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_preserves_quoted_punctuation_and_surrogate_pairs() {
        let data = json!(["a,b:c\"d", "\u{7f}", "😃"]);
        assert_eq!(
            bounded_result(&data, false),
            r#"["a,b:c\"d", "\u007f", "\ud83d\ude03"]"#
        );
        let below = json!({"key":"a".repeat(MAX_TOOL_EVENT_CHARS - 11)});
        assert_eq!(ascii_json(&below).len(), MAX_TOOL_EVENT_CHARS);
        assert_eq!(bounded_args(&below), below);
    }
    #[test]
    fn truncated_result_is_valid_json_with_exact_character_prefix() {
        for error in [true, false] {
            let mut source = "日".repeat(MAX_TOOL_EVENT_CHARS);
            assert_eq!(bounded_result(&json!(source), error), source);
            source.push('!');
            let wire = bounded_result(&json!(source), error);
            let decoded: Value = serde_json::from_str(&wire).unwrap();
            assert_eq!(decoded["truncated"], true);
            let key = if error { "error" } else { "output" };
            assert_eq!(
                decoded[key].as_str().unwrap().chars().count(),
                MAX_TOOL_EVENT_CHARS / 2
            );
            assert!(wire.is_ascii());
        }
    }
    #[test]
    fn args_keep_locations_and_cap_the_result_field_count() {
        let mut args = json!({"path":"x","body":"😀".repeat(10000),"count":5});
        let shortened = bounded_args(&args);
        assert_eq!(shortened["body"].as_str().unwrap().chars().count(), 4096);
        assert_eq!(args["body"].as_str().unwrap().chars().count(), 10000);
        args["body"] = json!("a".repeat(MAX_TOOL_EVENT_CHARS));
        let shortened = bounded_args(&args);
        assert_eq!(shortened["path"], "x");
        assert_eq!(shortened["count"], "5");
        for n in 0..70 {
            args[format!("item_{n}")] = json!(n);
        }
        assert_eq!(bounded_args(&args).as_object().unwrap().len(), 64);
    }
}
