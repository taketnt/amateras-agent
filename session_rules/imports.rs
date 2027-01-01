//! Validate a batch before storage. The return value preserves input indexes;
//! callers must inspect all failures before committing an atomic import.
use serde_json::{json, Value};
use std::collections::HashSet;

pub const IMPORT_MAX_MESSAGES_PER_SESSION: usize = 10_000;
pub const IMPORT_MAX_TOTAL_MESSAGES: usize = 50_000;
pub const IMPORT_MAX_SESSION_BYTES: usize = 5 * 1024 * 1024;
pub const IMPORT_MAX_TOTAL_BYTES: usize = 25 * 1024 * 1024;
pub const IMPORT_INT_MIN: i64 = i64::MIN;
pub const IMPORT_INT_MAX: i64 = i64::MAX;
pub const IMPORT_SESSION_TEXT_FIELDS: [&str; 16] = [
    "source",
    "user_id",
    "model",
    "system_prompt",
    "end_reason",
    "cwd",
    "git_branch",
    "git_repo_root",
    "billing_provider",
    "billing_base_url",
    "billing_mode",
    "cost_status",
    "cost_source",
    "pricing_version",
    "title",
    "project_id",
];
pub const IMPORT_MESSAGE_TEXT_FIELDS: [&str; 8] = [
    "tool_call_id",
    "tool_name",
    "effect_disposition",
    "finish_reason",
    "reasoning",
    "reasoning_content",
    "platform_message_id",
    "message_id",
];
pub const IMPORT_MESSAGE_JSON_FIELDS: [&str; 5] = [
    "reasoning_details",
    "codex_reasoning_items",
    "codex_message_items",
    "absorbed_message_uids",
    "tool_call_uids",
];
pub const IMPORT_INT_FIELDS: [&str; 6] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "api_call_count",
];
pub const IMPORT_FLOAT_FIELDS: [&str; 3] = ["ended_at", "estimated_cost_usd", "actual_cost_usd"];

#[derive(Default)]
struct Totals {
    bytes: usize,
    messages: usize,
}
fn timestamp(v: &Value) -> bool {
    let n = match v {
        Value::Null => return true,
        Value::Bool(b) => Some(f64::from(*b)),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => v.as_f64(),
    };
    n.is_some_and(|n| (0.0..=4_200_000_000.0).contains(&n))
}
fn check_text(row: &mut Value, key: &str) -> Result<(), String> {
    if !row[key].is_null() && !row[key].is_string() {
        return Err(format!("{key} must be a string"));
    }
    if row.get(key).is_none() {
        row[key] = Value::Null
    }
    Ok(())
}
fn int_check(v: &Value, key: &str) -> Result<(), String> {
    if v.is_u64() && !v.is_i64() {
        return Err(format!("{key} is outside SQLite's integer range"));
    }
    Ok(())
}
fn token_count(value: &Value) -> Result<Value, String> {
    let range = "token_count is outside SQLite's integer range";
    let invalid = "token_count must be an integer";
    let n = match value {
        Value::Null => return Ok(Value::Null),
        Value::Bool(b) => i64::from(*b),
        Value::String(s) => s.trim().parse::<i64>().map_err(|e| match e.kind() {
            std::num::IntErrorKind::PosOverflow | std::num::IntErrorKind::NegOverflow => range,
            _ => invalid,
        })?,
        Value::Number(n) if n.is_i64() => n.as_i64().unwrap(),
        Value::Number(n) if n.is_f64() => {
            let x = n.as_f64().unwrap().trunc();
            if !(i64::MIN as f64..-(i64::MIN as f64)).contains(&x) {
                return Err(range.into());
            }
            x as i64
        }
        Value::Number(_) => return Err(range.into()),
        _ => return Err(invalid.into()),
    };
    Ok(n.into())
}

// serde_json rejects NaN, Infinity and overflowing exponents. Distinguish
// those from opaque malformed text, which legacy JSON-backed cells may store.
fn contains_nonfinite(raw: &str) -> bool {
    let mut quoted = false;
    let mut escape = false;
    let mut start = None;
    let mut from = 0;
    let mut rewritten = String::new();
    for (i, c) in raw.char_indices().chain(std::iter::once((raw.len(), ' '))) {
        if quoted {
            if escape {
                escape = false
            } else if c == '\\' {
                escape = true
            } else if c == '"' {
                quoted = false
            }
            continue;
        }
        if c.is_ascii_whitespace() || "{}[],:\"".contains(c) {
            if let Some(a) = start.take() {
                let token = &raw[a..i];
                if matches!(token, "NaN" | "Infinity" | "-Infinity")
                    || (token.parse::<f64>().is_ok_and(|x| !x.is_finite())
                        && serde_json::from_str::<Value>(token)
                            .is_err_and(|e| e.to_string().starts_with("number out of range")))
                {
                    rewritten.push_str(&raw[from..a]);
                    rewritten.push('0');
                    from = i;
                }
            }
            quoted = c == '"';
        } else if start.is_none() {
            start = Some(i)
        }
    }
    if from == 0 {
        return false;
    }
    rewritten.push_str(&raw[from..]);
    serde_json::from_str::<Value>(&rewritten).is_ok()
}
fn config(v: &Value) -> Result<Value, String> {
    match v {
        Value::Null => Ok(Value::Null),
        Value::Object(_) => Ok(v.to_string().into()),
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Object(_)) => Ok(v.clone()),
            Ok(_) => Err("model_config must be a JSON object".into()),
            Err(_) if contains_nonfinite(s) => {
                Err("non-finite number at session.model_config".into())
            }
            Err(_) => Err("model_config must be valid JSON".into()),
        },
        _ => Err("model_config must be a JSON object".into()),
    }
}
fn normalize_message(m: &Value, index: usize) -> Result<Value, String> {
    let mut row = m.clone();
    if row["role"].as_str().is_none_or(|s| s.is_empty()) {
        return Err(format!("messages[{index}].role must be a non-empty string"));
    }
    for key in IMPORT_MESSAGE_TEXT_FIELDS {
        check_text(&mut row, key)?
    }
    row["token_count"] = token_count(&row["token_count"])?;
    let path = format!("session.messages[{index}]");
    if !timestamp(&row["timestamp"]) {
        return Err(format!(
            "{path}.timestamp must be a supported Unix timestamp"
        ));
    }
    int_check(&row["content"], &format!("{path}.content"))?;
    for key in IMPORT_MESSAGE_JSON_FIELDS {
        if let Some(s) = row[key].as_str() {
            if serde_json::from_str::<Value>(s).is_err() && contains_nonfinite(s) {
                return Err(format!("non-finite number at {path}.{key}"));
            }
        }
    }
    Ok(row)
}
fn payload_size(raw: &serde_json::Map<String, Value>) -> usize {
    // Count compact UTF-8 bytes without cloning derived timings or serializing the whole session.
    let mut size = 2;
    for (key, value) in raw {
        if key == "timings" {
            continue;
        }
        if size > 2 {
            size += 1
        }
        size += serde_json::to_string(key).unwrap().len() + 1 + value.to_string().len();
        if size > IMPORT_MAX_SESSION_BYTES {
            break;
        }
    }
    size
}
fn normalize(
    raw: &Value,
    id: &str,
    seen: &HashSet<String>,
    totals: &mut Totals,
) -> Result<Value, String> {
    let map = raw.as_object().ok_or("session must be an object")?;
    if id.is_empty() {
        return Err("session id is required".into());
    }
    if id.chars().any(char::is_control) {
        return Err("session id contains control characters".into());
    }
    if seen.contains(id) {
        return Err("duplicate session id".into());
    }
    let messages: &[Value] = match &raw["messages"] {
        Value::Array(list) => list,
        Value::Null | Value::Bool(false) => &[],
        Value::String(s) if s.is_empty() => &[],
        Value::Object(m) if m.is_empty() => &[],
        v if v.as_f64() == Some(0.0) => &[],
        _ => return Err("messages must be a list".into()),
    };
    if messages.len() > IMPORT_MAX_MESSAGES_PER_SESSION {
        return Err("messages exceeds the per-session import limit".into());
    }
    if !messages.iter().all(Value::is_object) {
        return Err("messages must contain only objects".into());
    }
    let bytes = payload_size(map);
    if bytes > IMPORT_MAX_SESSION_BYTES {
        return Err("session exceeds the import size limit".into());
    }
    totals.bytes = totals.bytes.saturating_add(bytes);
    if totals.bytes > IMPORT_MAX_TOTAL_BYTES {
        return Err("import exceeds the total size limit".into());
    }
    let mut session = raw.clone();
    session["id"] = id.into();
    session["model_config"] = config(&session["model_config"])?;
    for key in std::iter::once("parent_session_id").chain(IMPORT_SESSION_TEXT_FIELDS) {
        check_text(&mut session, key)?
    }
    if !timestamp(&session["started_at"]) {
        return Err("session.started_at must be a supported Unix timestamp".into());
    }
    // Value cannot represent a non-finite float in the outer payload.
    for field in IMPORT_INT_FIELDS {
        int_check(&session[field], field)?
    }
    let clean = messages
        .iter()
        .enumerate()
        .map(|(i, v)| normalize_message(v, i))
        .collect::<Result<Vec<_>, _>>()?;
    totals.messages = totals.messages.saturating_add(clean.len());
    if totals.messages > IMPORT_MAX_TOTAL_MESSAGES {
        return Err("messages exceeds the total import limit".into());
    }
    let mut item = json!({});
    item["session"] = session;
    item["messages"] = Value::Array(clean);
    Ok(item)
}
pub fn validate_import_payload(sessions: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let mut seen = HashSet::new();
    let mut totals = Totals::default();
    let (mut accepted, mut errors) = (vec![], vec![]);
    for (index, raw) in sessions.iter().enumerate() {
        let id = match &raw["id"] {
            Value::String(s) => s.trim().to_owned(),
            Value::Number(n) if n.as_f64() != Some(0.0) => n.to_string(),
            _ => String::new(),
        };
        match normalize(raw, &id, &seen, &mut totals) {
            Ok(mut item) => {
                item["index"] = index.into();
                seen.insert(id);
                accepted.push(item)
            }
            Err(error) => {
                let mut e = json!({"index":index,"error":error});
                if !id.is_empty() {
                    e["session_id"] = id.into()
                }
                errors.push(e)
            }
        }
    }
    (accepted, errors)
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    CleanMessage {
        content,
        role,
        timestamp,
    }
    Raw {
        id || "",
        messages || [],
    }
}

crate::native::inputs::required! {
    Item {
        messages,
    }
    Totals {
        bytes,
        messages,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    CleanSession {
        model_config,
        started_at,
    }
}

crate::native::inputs::assign! {
    CleanSession {
        set_id ["id"],
        set_model_config ["model_config"],
    }
    Item {
        set_session_id ["session_id"],
    }
}

crate::native::inputs::normalized! {
    Raw {
        id_strip ["id"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_valid_rows_without_touching_input() {
        let input = json!({"id":" X ","started_at":"4200000000","model_config":{"k":"猫"},"messages":[{"role":"user","content":"😀","token_count":" 123 ","timestamp":0}]});
        let (ok, errors) = validate_import_payload(std::slice::from_ref(&input));
        assert!(errors.is_empty());
        assert_eq!(ok[0]["session"]["id"], "X");
        assert_eq!(input["id"], " X ");
        assert_eq!(ok[0]["messages"][0]["token_count"], 123);
        assert_eq!(ok[0]["messages"][0].get("tool_call_id"), Some(&Value::Null));
        assert_eq!(
            serde_json::from_str::<Value>(ok[0]["session"]["model_config"].as_str().unwrap())
                .unwrap(),
            json!({"k":"猫"})
        );
    }
    #[test]
    fn reports_every_invalid_entry_and_only_reserves_successful_ids() {
        let (ok, errors) = validate_import_payload(&[
            json!(false),
            json!({"id":"a\u{85}b"}),
            json!({"id":"s","source":4}),
            json!({"id":"s"}),
            json!({"id":" s "}),
            json!({"id":"bad","messages":[false]}),
        ]);
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0]["index"], 3);
        assert_eq!(errors.len(), 5);
        assert!(errors[0].get("session_id").is_none());
        assert_eq!(errors[1]["error"], "session id contains control characters");
        assert_eq!(errors[3]["error"], "duplicate session id");
        assert_eq!(errors[4]["index"], 5);
    }
    #[test]
    fn checks_finite_numbers_in_nested_json_while_preserving_opaque_text() {
        for s in [
            r#"{"x":[1e309]}"#,
            r#"{"x":NaN}"#,
            "-Infinity",
            "[Infinity]",
        ] {
            let (_, errors) = validate_import_payload(&[
                json!({"id":"a","messages":[{"role":"assistant","reasoning_details":s}]}),
                json!({"id":"b","model_config":s}),
            ]);
            assert_eq!(errors.len(), 2, "{s}");
            assert!(errors[0]["error"].as_str().unwrap().contains("non-finite"));
        }
        for s in [
            "malformed: NaN",
            r#"["Infinity", "1e309"]"#,
            r#"{"x":"a\"NaN"}"#,
        ] {
            let (ok, errors) = validate_import_payload(&[
                json!({"id":"a","messages":[{"role":"assistant","reasoning_details":s}]}),
            ]);
            assert!(errors.is_empty());
            assert_eq!(ok[0]["messages"][0]["reasoning_details"], s);
        }
    }
    #[test]
    fn integer_bounds_timestamps_and_config() {
        for invalid in [
            json!({"input_tokens":u64::MAX}),
            json!({"started_at":-1}),
            json!({"started_at":"NaN"}),
            json!({"model_config":"[]"}),
            json!({"model_config":"broken"}),
            json!({"messages":[{"role":""}]}),
            json!({"messages":[{"role":"a","token_count":"9223372036854775808"}]}),
            json!({"messages":[{"role":"a","content":u64::MAX}]}),
            json!({"messages":[{"role":"a","timestamp":4200000001u64}]}),
        ] {
            let mut v = invalid;
            v["id"] = "s".into();
            assert_eq!(validate_import_payload(&[v]).1.len(), 1);
        }
        assert_eq!(token_count(&json!(i64::MIN)).unwrap(), i64::MIN);
        assert_eq!(token_count(&json!("-123")).unwrap(), -123);
        assert_eq!(token_count(&json!(12.9)).unwrap(), 12);
    }
    #[test]
    fn totals_include_rejected_oversize_rows_and_skip_timings() {
        let payload = json!({"id":"s","timings":"ignored","messages":[{"role":"a"}]});
        let measured = payload_size(payload.as_object().unwrap());
        assert_eq!(measured, r#"{"id":"s","messages":[{"role":"a"}]}"#.len());
        let mut totals = Totals {
            bytes: IMPORT_MAX_TOTAL_BYTES - measured,
            messages: IMPORT_MAX_TOTAL_MESSAGES - 1,
        };
        let seen = HashSet::new();
        assert!(normalize(&payload, "s", &seen, &mut totals).is_ok());
        assert!(normalize(&payload, "s", &seen, &mut totals).is_err());
        assert!(totals.bytes > IMPORT_MAX_TOTAL_BYTES);
        totals.bytes = 0;
        assert!(normalize(&payload, "s", &seen, &mut totals).is_err());
        assert!(totals.messages > IMPORT_MAX_TOTAL_MESSAGES);
        let oversize =
            json!({"id":"s","messages":vec![Value::Null;IMPORT_MAX_MESSAGES_PER_SESSION+1]});
        assert!(validate_import_payload(&[oversize]).1[0]["error"]
            .as_str()
            .unwrap()
            .contains("per-session"));
    }
}
