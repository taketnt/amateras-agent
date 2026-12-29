//! Bound both payload size and escaped JSON size for gateway tool events.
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
    for (key, v) in args.as_object().into_iter().flatten().take(64) {
        if remaining == 0 {
            break;
        }
        let name: String = key.chars().take(256).collect();
        let text = v
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| ascii_json(v));
        let text: String = text.chars().take(remaining.min(4096)).collect();
        let used = ascii_json(&json!([name, text])).len();
        if used > remaining + MAX_TOOL_EVENT_CHARS / 2 {
            break;
        }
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
    let mut part = String::new();
    let mut remaining = MAX_TOOL_EVENT_CHARS - 64;
    for c in text.chars().take(MAX_TOOL_EVENT_CHARS / 2) {
        let n = match c {
            '"' | '\\' | '\n' | '\r' | '\t' => 2,
            ' '..='~' => 1,
            _ => 6 * c.len_utf16(),
        };
        if n > remaining {
            break;
        }
        remaining -= n;
        part.push(c);
    }
    let mut out = json!({"truncated":true});
    out[if is_error { "error" } else { "output" }] = json!(part);
    ascii_json(&out)
}
