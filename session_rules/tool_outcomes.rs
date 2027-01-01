//! Distinguish executor interruption from a conservative refusal to replay.
use serde_json::{Deserializer, Value};

fn interrupted(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    marked(&line, "[command interrupted") || marked(&line, "[execution interrupted")
}
fn marked(line: &str, prefix: &str) -> bool {
    line.ends_with(']')
        && line
            .strip_prefix(prefix)
            .and_then(|s| s.chars().next())
            .is_some_and(|c| !c.is_alphanumeric() && c != '_')
}
fn marker(line: &str) -> bool {
    line.starts_with("[Tool execution cancelled")
        || line.starts_with("[Tool execution skipped")
        || interrupted(line)
        || marked(&line.to_ascii_lowercase(), "[command timed out after")
}
fn failed(v: &Value) -> bool {
    !v["exit_code"].is_null() && v["exit_code"].as_f64() != Some(0.0) && v["exit_code"] != false
}
fn last(s: &str) -> &str {
    s.trim_end().rsplit('\n').next().unwrap_or("")
}

pub fn is_interrupted_tool_result(content: &Value) -> bool {
    let Some(text) = content.as_str() else {
        return false;
    };
    if !text.trim_start().starts_with('{') {
        return interrupted(last(text));
    }
    serde_json::from_str::<Value>(text)
        .is_ok_and(|v| failed(&v) && v["output"].as_str().is_some_and(|s| interrupted(last(s))))
}
fn leading(s: &str) -> Option<Value> {
    let s = s.trim_start();
    if !s.starts_with('{') {
        return None;
    }
    Deserializer::from_str(s).into_iter::<Value>().next()?.ok()
}
fn unfinished(v: &Value) -> bool {
    let error = v["error"].as_str().unwrap_or("");
    let teardown = error
        .strip_prefix("MCP call failed: RuntimeError: MCP ")
        .and_then(|s| s.split_once(" was aborted by a "))
        .is_some_and(|(who, why)| {
            !who.is_empty()
                && why
                    .split_once(" teardown;")
                    .is_some_and(|(s, _)| !s.is_empty())
        });
    v["outcome_uncertain"] == true
        || teardown
        || error == "MCP call interrupted: user sent a new message"
        || error.starts_with("MCP call failed: TimeoutError:")
        || matches!(
            v["code"].as_str(),
            Some("timeout_outcome_unknown" | "transport_outcome_unknown")
        )
        || matches!(v["outcome"].as_str(), Some("cancelled" | "timed_out"))
        || matches!(
            v["status"].as_str(),
            Some("cancelled" | "interrupted" | "timeout")
        )
        || v["exit_code"].as_f64() == Some(124.0)
        || (failed(v) && v["output"].as_str().is_some_and(|s| marker(last(s).trim())))
}
fn spill(text: &str) -> bool {
    let Some((_, tail)) = text.split_once("<persisted-output>") else {
        return false;
    };
    let prefix = "\nPreview (first ";
    for (offset, _) in tail.match_indices(prefix) {
        let Some((count, body)) = tail[offset + prefix.len()..].split_once(" chars):\n") else {
            continue;
        };
        let Ok(length) = count.parse::<usize>() else {
            continue;
        };
        if let Some(rest) = body.strip_prefix("<tool-result-metadata>\n") {
            let Some(meta) = leading(rest) else {
                return true;
            };
            return unfinished(&meta)
                || (meta.get("text_field").is_some()
                    && failed(&meta)
                    && body
                        .rsplit_once("\n</persisted-output>")
                        .map(|(s, _)| s.chars().count())
                        != Some(length));
        }
        return body.starts_with('{') && leading(body).as_ref().is_none_or(unfinished);
    }
    false
}
fn unfinished_text(s: &str) -> bool {
    if leading(s).as_ref().is_some_and(unfinished) || spill(s) {
        return true;
    }
    let mut rest = s;
    for raw in s.split_inclusive(['\n', '\r']) {
        let line = raw.trim();
        if marker(line)
            || line.ends_with(" chars. Full output could not be saved to sandbox.]")
            || leading(if line == "{" { rest } else { line })
                .as_ref()
                .is_some_and(unfinished)
        {
            return true;
        }
        rest = &rest[raw.len()..];
    }
    false
}
pub fn is_unfinished_tool_result(row: &Value) -> bool {
    if row["effect_disposition"] == "unknown" {
        return true;
    }
    match &row["content"] {
        Value::String(s) => unfinished_text(s),
        Value::Array(parts) => parts
            .iter()
            .any(|p| p["type"] == "text" && p["text"].as_str().is_some_and(unfinished_text)),
        _ => true,
    }
}

crate::native::patterns::compiled!(
    INTERRUPT_MARKER_LINE_PATTERN,
    r#"(?i)\A(?:^\[(?:command|execution) interrupted\b[^\n]*\]\s*$)"#
);

crate::native::patterns::compiled!(
    TIMEOUT_MARKER_LINE_PATTERN,
    r#"(?i)^\[command timed out after\b[^\n]*\]\s*$"#
);

crate::native::patterns::compiled!(
    SPILL_PREVIEW_LINE_PATTERN,
    r#"(?m)^Preview \(first (\d+) chars\):\n"#
);

crate::native::patterns::compiled!(
    MCP_TEARDOWN_ERROR_PATTERN,
    r#"^MCP call failed: RuntimeError: MCP .+ was aborted by a .+ teardown;"#
);

crate::native::inputs::fields! {
    Message {
        content,
        effect_disposition,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text,
        type_field ["type"],
    }
}

pub const TIMEOUT_EXIT_CODE: usize = 124;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Envelope {
        code,
        error,
        exit_code,
        outcome,
        outcome_uncertain,
        output,
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Envelope {
        text_field ["text_field"],
    }
}

crate::native::inputs::checks! {
    Envelope {
        outcome_uncertain_is_true ["outcome_uncertain"] eq => true,
    }
    Message {
        effect_disposition_is_unknown ["effect_disposition"] eq => "unknown",
    }
    Part {
        type_is_text ["type"] eq => "text",
    }
}
