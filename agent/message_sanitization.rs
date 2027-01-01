//! Pure transformations for outgoing messages and tool-call identities.
use crate::session_rules::turns::coalesce_tool_call_id;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

fn hashed_id(seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    format!("call_{}", &format!("{digest:x}")[..12])
}
pub fn deterministic_call_id(fn_name: &str, arguments: &str, index: usize) -> String {
    hashed_id(&format!("{fn_name}:{arguments}:{index}"))
}
pub fn uniquify_tool_call_ids(calls: &mut [Value], taken: &[String]) {
    let mut seen = taken.iter().cloned().collect::<HashSet<_>>();
    for call in calls {
        let cid = coalesce_tool_call_id(call);
        if cid.is_empty() || seen.insert(cid.to_owned()) {
            continue;
        }
        let mut n = 2;
        let replacement = loop {
            let candidate = format!("{cid}_d{n}");
            if seen.insert(candidate.clone()) {
                break candidate;
            }
            n += 1;
        };
        let id = call["id"]
            .as_str()
            .and_then(|s| s.split_once('|'))
            .map_or_else(
                || replacement.clone(),
                |(_, suffix)| format!("{replacement}|{suffix}"),
            );
        call["id"] = id.into();
        if call["call_id"].as_str().is_some_and(|s| !s.is_empty()) {
            call["call_id"] = replacement.into();
        }
    }
}
pub fn normalize_provider_tool_call_ids(calls: &mut [Value]) {
    const PREFIX: &str = "chatcmpl-tool-";
    if calls.len() < 2
        || !calls
            .iter()
            .all(|c| coalesce_tool_call_id(c).starts_with(PREFIX))
    {
        return;
    }
    for call in calls {
        for key in ["id", "call_id"] {
            let Some(s) = call[key].as_str().map(str::trim) else {
                continue;
            };
            let split = s.find('|').unwrap_or(s.len());
            let primary = s[..split].trim();
            if primary.starts_with(PREFIX) {
                let id = hashed_id(primary) + &s[split..];
                call[key] = id.into();
            }
        }
    }
}
pub fn coerce_tool_name(name: &str, fallback: &str) -> String {
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    if (1..=64).contains(&name.len()) && name.chars().all(valid) {
        return name.into();
    }
    let mut out = String::new();
    for c in name.trim().chars() {
        if !valid(c) || c == '_' {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
        } else {
            out.push(c);
        }
    }
    let fixed = out.trim_end_matches('_');
    if fixed.is_empty() {
        fallback.into()
    } else {
        fixed.chars().take(64).collect()
    }
}
pub fn normalize_finish_reason(raw: &str) -> String {
    match raw.to_lowercase().as_str() {
        "max_tokens" => "length",
        "end" => "stop",
        "function_call" => "tool_calls",
        s => s,
    }
    .to_owned()
}
pub fn serialized_messages_bytes(rows: &[Value]) -> usize {
    if rows.is_empty() {
        0
    } else {
        serde_json::to_vec(rows).map_or(0, |b| b.len())
    }
}
pub use super::agent_runtime_helpers_placeholders::INTERRUPTED_PLACEHOLDER;
pub fn close_interrupted_tool_sequence(
    rows: &mut Vec<Value>,
    final_response: Option<&str>,
    stopped: bool,
) -> bool {
    if !rows.last().is_some_and(|r| r["role"] == "tool") {
        return false;
    }
    let text = final_response.unwrap_or_default().trim();
    let mut row = if text.is_empty() || text == INTERRUPTED_PLACEHOLDER {
        super::agent_runtime_helpers_placeholders::hidden_interrupt_placeholder_row()
    } else {
        json!({"role":"assistant","content":text})
    };
    if stopped {
        row["finish_reason"] = "interrupted".into();
        row["display_metadata"] = json!({"interrupted":true});
    }
    rows.push(row);
    true
}
pub fn escape_invalid_chars_in_json_strings(raw: &str) -> String {
    let mut quoted = false;
    let mut out = String::with_capacity(raw.len());
    let mut iter = raw.chars();
    while let Some(c) = iter.next() {
        match c {
            '\\' if quoted => {
                out.push(c);
                out.extend(iter.next());
            }
            '"' => {
                out.push(c);
                quoted = !quoted;
            }
            c if quoted && c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            _ => out.push(c),
        }
    }
    out
}
fn rebalance(raw: &str) -> Option<String> {
    let mut stack = Vec::new();
    let mut quoted = false;
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if quoted && c == '\\' {
            out.push(c);
            out.push(chars.next()?);
            continue;
        }
        if c == '"' {
            quoted = !quoted;
        }
        if !quoted {
            match c {
                '{' => stack.push('}'),
                '[' => stack.push(']'),
                '}' | ']' => {
                    if out.trim_end().ends_with(',') {
                        out.truncate(out.trim_end().len() - 1);
                    }
                    if let Some(i) = stack.iter().rposition(|&v| v == c) {
                        out.extend(stack.drain(i + 1..).rev());
                        stack.pop();
                    }
                }
                _ => {}
            }
        }
        out.push(c);
    }
    if quoted {
        return None;
    }
    out.extend(stack.into_iter().rev());
    Some(out)
}
/// For replay repair only. An unrepairable call is never an authorization to dispatch.
pub fn repair_tool_call_arguments(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() || raw == "None" {
        return "{}".into();
    }
    let escaped = escape_invalid_chars_in_json_strings(raw);
    if let Ok(v) = serde_json::from_str::<Value>(&escaped) {
        return v.to_string();
    }
    let Some(mut fixed) = rebalance(&escaped) else {
        return "{}".into();
    };
    for _ in 0..=50 {
        if serde_json::from_str::<Value>(&fixed).is_ok() {
            return fixed;
        }
        match fixed.chars().next_back() {
            Some('}') if fixed.matches('}').count() > fixed.matches('{').count() => {
                fixed.pop();
            }
            Some(']') if fixed.matches(']').count() > fixed.matches('[').count() => {
                fixed.pop();
            }
            _ => break,
        }
    }
    "{}".into()
}

/// Rust strings are already valid UTF-8. ASCII-only retry rewrites values
/// without touching durable row snapshots or changing object keys.
pub fn sanitize_outbound_kwargs(value: &mut Value, force_ascii: bool) -> bool {
    if !force_ascii {
        return false;
    }
    let mut stack = vec![value];
    let mut changed = false;
    while let Some(node) = stack.pop() {
        match node {
            Value::String(s) if !s.is_ascii() => {
                s.retain(|c| c.is_ascii());
                changed = true;
            }
            Value::Array(a) => stack.extend(a.iter_mut()),
            Value::Object(m) => stack.extend(
                m.iter_mut()
                    .filter(|(k, _)| k.as_str() != "_db_row_snapshot")
                    .map(|(_, v)| v),
            ),
            _ => {}
        }
    }
    changed
}
pub fn strip_internal_markup(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut cursor = 0;
    let mut scan = 0;
    while let Some(i) = lower[scan..].find("<toolcall>") {
        let start = scan + i;
        let tail = &lower[start + 10..];
        if let Some(end) = tail.find("</toolcall>") {
            if tail[..end].contains("<toolcall>") {
                scan = start + 10;
                continue;
            }
            out.push_str(&text[cursor..start]);
            out.push_str("[processing...]");
            cursor = start + 10 + end + 11;
            scan = cursor;
        } else if text[..start]
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .trim_matches([' ', '\t'])
            .is_empty()
        {
            out.push_str(&text[cursor..start]);
            out.push_str("[processing...]");
            return out;
        } else {
            scan = start + 10;
        }
    }
    out + &text[cursor..]
}
fn image(part: &Value) -> bool {
    matches!(
        part["type"].as_str(),
        Some("image" | "image_url" | "input_image")
    )
}
pub fn messages_carry_images(rows: &[Value]) -> bool {
    rows.iter()
        .any(|m| m["content"].as_array().is_some_and(|a| a.iter().any(image)))
}
pub fn looks_like_image_content_rejection(body: &str) -> bool {
    let body = body.to_lowercase();
    [
        "only 'text' content type is supported",
        "only text content type is supported",
        "image_url is not supported",
        "image content is not supported",
        "multimodal is not supported",
        "multimodal content is not supported",
        "multimodal input is not supported",
        "vision is not supported",
        "vision input is not supported",
        "does not support images",
        "does not support image input",
        "does not support multimodal",
        "does not support vision",
        "model does not support image",
        "unexpected item type in content",
        "image_url'. expected",
        "unknown variant `image_url`, expected `text`",
        "unknown variant image_url, expected text",
        "no endpoints found that support image input",
        "is not a multimodal model",
    ]
    .iter()
    .any(|&s| body.contains(s))
}
pub fn looks_like_corrupt_image_rejection(body: &str) -> bool {
    let body = body.to_lowercase();
    [
        "image data you provided does not represent a valid image",
        "failed to decode image",
    ]
    .iter()
    .any(|&s| body.contains(s))
}
pub fn strip_request_images(rows: &mut Vec<Value>, mut reset_dedup: impl FnMut()) -> bool {
    let mut changed = false;
    let mut tool = false;
    rows.retain_mut(|row| {
        let Some(parts) = row.get_mut("content").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = parts.len();
        parts.retain(|v| !image(v));
        if parts.len() == before {
            return true;
        }
        let empty = parts.is_empty();
        changed = true;
        tool |= row["role"] == "tool";
        if empty {
            if row["role"] != "tool" && row["tool_calls"].as_array().is_none_or(Vec::is_empty) {
                return false;
            }
            row["content"] = "[image content removed — server does not support images]".into();
        }
        if let Some(map) = row.as_object_mut() {
            for k in ["_db_persisted", "api_content", "codex_message_items"] {
                map.remove(k);
            }
            for k in ["anthropic_content_blocks", "bedrock_content_blocks"] {
                if let Some(blocks) = map.get_mut(k).and_then(Value::as_array_mut) {
                    blocks.retain(|b| !image(b) && b.get("image").is_none());
                }
            }
        }
        true
    });
    if tool {
        reset_dedup();
    }
    changed
}
const RC: &str = "reasoning_content";
const R: &str = "reasoning";
const RD: &str = "reasoning_details";
pub const REASONING_CARRIERS: [&str; 3] = [RC, R, RD];
pub fn apply_reasoning_content_policy(
    source: &Value,
    dest: &mut Value,
    pad: bool,
    carriers: Option<&[&str]>,
) {
    if source["role"] != "assistant" {
        return;
    }
    let Some(map) = dest.as_object_mut() else {
        return;
    };
    let text = [RC, R]
        .into_iter()
        .filter_map(|k| source[k].as_str())
        .find(|s| !s.trim().is_empty());
    let enabled = |key: &str| carriers.is_some_and(|keys| keys.contains(&key));
    let rc = if carriers.is_none() && pad {
        let prior = source[RC].as_str().or_else(|| {
            source[R]
                .as_str()
                .filter(|_| source["tool_calls"].as_array().is_none_or(Vec::is_empty))
        });
        Some(prior.filter(|s| !s.is_empty()).unwrap_or(" "))
    } else if enabled(RC) {
        text.or(pad.then_some(" "))
    } else {
        None
    };
    for (k, v) in [(RC, rc), (R, text.filter(|_| enabled(R)))] {
        if let Some(s) = v {
            map.insert(k.into(), s.into());
        } else {
            map.remove(k);
        }
    }
    if carriers.is_some() && !enabled(RD) {
        if let Some(Value::Array(mut details)) = map.remove(RD) {
            details.retain(|d| {
                d["type"]
                    .as_str()
                    .is_some_and(|s| s.ends_with(".native_assistant"))
            });
            if !details.is_empty() {
                map.insert(RD.into(), Value::Array(details));
            }
        }
    }
}
pub fn reapply_reasoning_echo(
    messages: &mut [Value],
    pad: bool,
    carriers: Option<&[&str]>,
) -> usize {
    let mut changed = 0;
    for msg in messages {
        if msg["role"] != "assistant"
            || carriers.is_none() && pad && msg[RC].as_str().is_some_and(|v| !v.is_empty())
        {
            continue;
        }
        let source = msg.clone();
        apply_reasoning_content_policy(&source, msg, pad, carriers);
        changed += usize::from(REASONING_CARRIERS.iter().any(|&k| msg[k] != source[k]));
    }
    changed
}
pub fn rejected_reasoning_fields(body: &str, messages: &[Value]) -> HashSet<&'static str> {
    let body = body.to_lowercase();
    let paired = |key: &str| {
        messages
            .iter()
            .any(|m| m["role"] == "assistant" && m.get(RC).is_some() && m.get(key).is_some())
    };
    if body.contains("use one reasoning field per message") {
        return [R, RD].into_iter().filter(|k| paired(k)).collect();
    }
    let word = |c: char| !c.is_alphanumeric() && c != '_';
    if body
        .split("duplicate field")
        .skip(1)
        .any(|s| matches!(s.trim_start_matches(word).split(word).next(), Some(R | RC)))
    {
        return [R].into_iter().filter(|k| paired(k)).collect();
    }
    if ![
        "extra inputs are not permitted",
        "is unsupported",
        "no such field",
        "unknown field",
        "unrecognized request argument",
        "unrecognized field",
        "unknown parameter",
        "unexpected field",
        "additional propert",
        "unknown key",
    ]
    .iter()
    .any(|&s| body.contains(s))
    {
        return HashSet::new();
    }
    let sent = REASONING_CARRIERS
        .into_iter()
        .filter(|&k| {
            messages
                .iter()
                .any(|m| m["role"] == "assistant" && m.get(k).is_some())
        })
        .collect::<HashSet<_>>();
    if sent.contains(RC) && body.split(word).any(|v| v == RC) {
        return sent;
    }
    let r = sent.contains(R)
        && body.lines().any(|line| {
            line.split("messages").skip(1).any(|s| {
                s.chars()
                    .take(89)
                    .collect::<String>()
                    .split(word)
                    .any(|v| v == R)
            })
        });
    if r || sent.contains(RD) && body.split(word).any(|v| v == RD) {
        return sent.into_iter().filter(|&k| k != RC).collect();
    }
    HashSet::new()
}

pub fn lookup_json_closers(key: &str) -> Option<&'static str> {
    match key {
        "{" => Some("}"),
        "[" => Some("]"),
        _ => None,
    }
}

crate::native::patterns::compiled!(VALID_TOOL_NAME_PATTERN, r#"\A(?:[A-Za-z0-9_-]{1,64})\z"#);

crate::native::patterns::compiled!(
    DUPLICATE_FIELD_PATTERN,
    r#"duplicate field[^a-z0-9_]{0,4}([a-z_][a-z0-9_]*)"#
);

crate::native::inputs::fields! {
    ApiKwargs {
        tools,
    }
    Message {
        role,
    }
    Msg {
        content,
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        thinking,
        type_field ["type"],
    }
    Row {
        role,
        tool_call_id || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        role,
    }
}

crate::native::inputs::required! {
    ApiKwargs {
        tools,
    }
    Block {
        thinking,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ApiMsg {
        role,
    }
    Message {
        api_content,
    }
    SourceMsg {
        role,
        tool_calls,
    }
    Tc {
        function,
        id || "",
    }
}

crate::native::inputs::edits! {
    Shadow {
        pop_reasoning_content remove ["reasoning_content"] => null,
    }
}

crate::native::inputs::assign! {
    ApiKwargs {
        set_tools ["tools"],
    }
    Msg {
        set_content ["content"],
    }
    Row {
        set_display_metadata ["display_metadata"],
        set_finish_reason ["finish_reason"] => "interrupted",
    }
    Shadow {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    ApiKwargs {
        tools_is_not_null ["tools"] ne => null,
    }
    ApiMsg {
        role_is_not_assistant ["role"] ne => "assistant",
    }
    Block {
        type_is_redacted_thinking ["type"] eq => "redacted_thinking",
        type_is_thinking ["type"] eq => "thinking",
    }
    Last {
        role_is_not_tool ["role"] ne => "tool",
    }
    Message {
        role_is_not_assistant ["role"] ne => "assistant",
    }
    Msg {
        has_tool_calls ["tool_calls"] truthy,
        role_is_tool ["role"] eq => "tool",
    }
    Row {
        role_is_tool ["role"] eq => "tool",
    }
    SourceMsg {
        role_is_not_assistant ["role"] ne => "assistant",
    }
}
