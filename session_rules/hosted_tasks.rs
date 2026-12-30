//! Local room-task normalization, input ordering and source-event binding.
use super::{
    hosted_attachments::{validate_task_manifest, MAX_TASK_ATTACHMENTS},
    hosted_rooms::{bounded_int, compact_json, identifier, text},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const MAX_IDENTIFIER_CHARS: usize = 128;
pub const MAX_PROMPT_BYTES: usize = 128 * 1024;
pub const MAX_RESULT_JSON_BYTES: usize = 256 * 1024;
pub const TERMINAL_TASK_RETENTION_SECONDS: u64 = 30 * 24 * 60 * 60;
pub const MAX_RETAINED_TERMINAL_TASKS: usize = 2048;
pub const MAX_TASK_PRUNE_BATCH: usize = 1000;
pub const NOT_REACHED_REASON: &str = "member_not_reached";
pub const MAX_TASK_INPUT_EVENTS: usize = 128;

/// No progress can be inferred for a turn that never reached its member.
pub fn seen_through(kind: &str, payload: &Value) -> i64 {
    if kind == "turn.deferred" && payload["reason"] == NOT_REACHED_REASON {
        return 0;
    }
    let seq = &payload["seen_through_seq"];
    seq.as_i64()
        .or_else(|| seq.as_bool().map(i64::from))
        .or_else(|| {
            seq.as_f64()
                .filter(|n| seq.is_f64() && *n >= i64::MIN as f64 && *n < -(i64::MIN as f64))
                .map(|n| n as i64)
        })
        .or_else(|| {
            let text = seq.as_str()?.trim();
            let mut digits = String::new();
            let mut prev_digit = false;
            for (i, c) in text.chars().enumerate() {
                if i == 0 && matches!(c, '+' | '-') {
                    digits.push(c);
                } else if c == '_' && prev_digit {
                    prev_digit = false;
                } else {
                    digits.push(char::from(b'0' + crate::utils::text::decimal(c)? as u8));
                    prev_digit = true;
                }
            }
            if !prev_digit {
                return None;
            }
            digits.parse().ok()
        })
        .unwrap_or(0)
}

pub fn validate_task_input(value: &Value) -> Result<Value, String> {
    if value.as_object().map(|m| m.len()) != Some(2)
        || value.get("watermark").is_none()
        || value.get("event_seqs").is_none()
    {
        return Err("invalid task input context".into());
    }
    let watermark = bounded_int(&value["watermark"], "invalid task input watermark", 0, None)?;
    let seqs = value["event_seqs"]
        .as_array()
        .filter(|a| (1..=MAX_TASK_INPUT_EVENTS).contains(&a.len()))
        .ok_or("task input context exceeded its bound")?;
    let mut previous = watermark;
    for s in seqs {
        previous = s
            .as_i64()
            .filter(|n| *n > previous)
            .ok_or("task input sequences must be increasing after the watermark")?;
    }
    Ok(json!({"watermark":watermark,"event_seqs":seqs}))
}

pub fn validate_bound_task_manifest(value: &Value) -> Result<Vec<Value>, String> {
    let entries = value
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("attachments must be a non-empty list")?;
    if entries.len() > MAX_TASK_ATTACHMENTS {
        return Err(format!(
            "task attachments must contain at most {MAX_TASK_ATTACHMENTS} entries"
        ));
    }
    let mut ids = Vec::with_capacity(entries.len());
    let mut files = Vec::with_capacity(entries.len());
    for entry in entries {
        let id = entry
            .get("event_id")
            .ok_or("task attachment requires event_id")?;
        ids.push(identifier(id, "attachment event_id", MAX_IDENTIFIER_CHARS)?);
        let mut file = entry.clone();
        file.as_object_mut().unwrap().remove("event_id");
        files.push(file);
    }
    let mut normalized = validate_task_manifest(&Value::Array(files))?;
    for (file, id) in normalized.iter_mut().zip(ids) {
        file["event_id"] = id.into();
    }
    Ok(normalized)
}

/// Return the normalized object, its canonical JSON and the SHA-256 of those exact bytes.
pub fn normalize_task_payload(value: &Value) -> Result<(Value, String, String), String> {
    const REQUIRED: [&str; 3] = ["prompt", "source_event_seq", "target_profile"];
    const OPTIONAL: [&str; 4] = [
        "target_member_id",
        "input_context",
        "attachments",
        "lead_routing",
    ];
    let map = value.as_object().ok_or("payload must be an object")?;
    let unknown: Vec<_> = map
        .keys()
        .map(String::as_str)
        .filter(|k| !REQUIRED.contains(k) && !OPTIONAL.contains(k))
        .collect();
    if !unknown.is_empty() {
        return Err(format!("unknown payload fields: {}", unknown.join(", ")));
    }
    let missing: Vec<_> = REQUIRED
        .into_iter()
        .filter(|k| !map.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        return Err(format!("missing payload fields: {}", missing.join(", ")));
    }
    let profile = identifier(
        &value["target_profile"],
        "target_profile",
        MAX_IDENTIFIER_CHARS,
    )?;
    let prompt = text(&value["prompt"], "prompt", MAX_PROMPT_BYTES, false)?;
    let seq = bounded_int(
        &value["source_event_seq"],
        "source_event_seq must be a positive integer",
        1,
        None,
    )?;
    let mut normalized = json!({"target_profile":profile,"prompt":prompt,"source_event_seq":seq});
    if let Some(context) = map.get("input_context") {
        normalized["input_context"] = validate_task_input(context)?;
    }
    if let Some(member) = map.get("target_member_id") {
        normalized["target_member_id"] =
            identifier(member, "target_member_id", MAX_IDENTIFIER_CHARS)?.into();
    }
    if let Some(files) = map.get("attachments") {
        normalized["attachments"] = validate_bound_task_manifest(files)?.into();
    }
    if let Some(lead) = map.get("lead_routing") {
        if lead != true {
            return Err("lead_routing must be true when present".into());
        }
        normalized["lead_routing"] = true.into();
    }
    let encoded = compact_json(&normalized, true);
    let digest = format!("{:x}", Sha256::digest(encoded.as_bytes()));
    Ok((normalized, encoded, digest))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Value {
        json!({"target_profile":" test ","prompt":" 声🌿 ","source_event_seq":4,"lead_routing":true})
    }
    #[test]
    fn canonical_encoding_matches_ascii_escaped_json() {
        let (payload, encoded, digest) = normalize_task_payload(&sample()).unwrap();
        assert_eq!(payload["target_profile"], "test");
        assert_eq!(payload["prompt"], " 声🌿 ");
        assert_eq!(
            encoded,
            r#"{"lead_routing":true,"prompt":" \u58f0\ud83c\udf3f ","source_event_seq":4,"target_profile":"test"}"#
        );
        assert_eq!(
            digest,
            "2993c6fd674a0370c061240ab4d89a9a0ce267c56363dcc1b511b29f2ae6de90"
        );
        assert_eq!(normalize_task_payload(&payload).unwrap().2, digest);
    }
    #[test]
    fn enforces_fields_and_raw_utf8_budget() {
        assert!(normalize_task_payload(&json!({"prompt":"only"})).is_err());
        for (field, v) in [
            ("unexpected", Value::Null),
            ("source_event_seq", json!(0)),
            ("source_event_seq", json!(true)),
            ("target_member_id", json!("../a")),
            ("target_profile", json!("x".repeat(129))),
            ("prompt", json!("  ")),
            ("lead_routing", json!(false)),
            ("lead_routing", json!(1)),
            ("attachments", json!([])),
        ] {
            let mut p = sample();
            p[field] = v;
            assert!(normalize_task_payload(&p).is_err(), "{field}");
        }
        let mut p = sample();
        let text = "🌿".repeat(MAX_PROMPT_BYTES / 4);
        p["prompt"] = json!(text);
        assert!(normalize_task_payload(&p).is_ok());
        p["prompt"] = json!(text + " ");
        assert!(normalize_task_payload(&p).is_err());
    }
    #[test]
    fn validates_order_and_watermark() {
        for bad in [
            json!([]),
            json!([1]),
            json!([2, 2]),
            json!([3, 2]),
            json!([true]),
            json!([2.0]),
            json!([u64::MAX]),
            json!((2..=130).collect::<Vec<_>>()),
        ] {
            assert!(validate_task_input(&json!({"watermark":1,"event_seqs":bad})).is_err());
        }
        assert!(validate_task_input(&json!({"watermark":true,"event_seqs":[2]})).is_err());
        let mut p = sample();
        p["input_context"] = json!({"watermark":1,"event_seqs":[2,i64::MAX]});
        assert_eq!(
            normalize_task_payload(&p).unwrap().0["input_context"],
            p["input_context"]
        );
    }
    #[test]
    fn event_binding_cannot_hide_duplicate_ids() {
        let mut file = json!({"attachment_id":format!("att_{}","c".repeat(32)),"name":"file","mime":"TEXT/PLAIN","kind":"file","size":100});
        assert!(validate_bound_task_manifest(&json!([file])).is_err());
        file["event_id"] = " ev:1 ".into();
        let mut p = sample();
        p["attachments"] = json!([file]);
        let normalized = normalize_task_payload(&p).unwrap().0;
        assert_eq!(normalized["attachments"][0]["event_id"], "ev:1");
        assert_eq!(normalized["attachments"][0]["mime"], "text/plain");
        let mut duplicate = file.clone();
        duplicate["event_id"] = "ev:2".into();
        assert!(validate_bound_task_manifest(&json!([file, duplicate])).is_err());
    }
    #[test]
    fn deferred_turn_has_no_progress() {
        let p = json!({"reason":NOT_REACHED_REASON,"seen_through_seq":"15"});
        assert_eq!(seen_through("turn.deferred", &p), 0);
        assert_eq!(seen_through("turn.completed", &p), 15);
        assert_eq!(seen_through("turn.completed", &json!({})), 0);
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn seen_sequence() {
        for seq in [json!("１２_３"), json!(123.5), json!(" +123 ")] {
            let payload = json!({"reason":NOT_REACHED_REASON,"seen_through_seq":seq});
            assert_eq!(seen_through("turn.completed", &payload), 123);
            assert_eq!(seen_through("turn.deferred", &payload), 0);
        }
    }
}
