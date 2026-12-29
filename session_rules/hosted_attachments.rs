//! Local room attachment metadata validation. No file access, fetches, or uploads.
use serde_json::{json, Value};
use std::collections::HashSet;

pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 8;
pub const MAX_ATTACHMENT_BYTES: u64 = 15_000_000;
pub const MAX_MESSAGE_ATTACHMENT_BYTES: u64 = 25_000_000;
pub const MAX_ROOM_ATTACHMENT_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_GATEWAY_BLOB_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_ROOM_ATTACHMENT_COUNT: usize = 50_000;
pub const MAX_GATEWAY_ATTACHMENT_COUNT: usize = 200_000;
pub const MAX_ROOM_UNCOMMITTED_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_ROOM_UNCOMMITTED_COUNT: usize = 64;
pub const MAX_TASK_ATTACHMENTS: usize = 16;
pub const MAX_TASK_ATTACHMENT_BYTES: u64 = 50_000_000;
pub const UNCOMMITTED_TTL_SECONDS: u64 = 60 * 60;
pub const DISBANDED_GRACE_SECONDS: u64 = 15 * 60;
pub const CLASSIC_ATTACHMENT_TTL_SECONDS: u64 = 7 * 24 * 60 * 60;
pub const MAX_ATTACHMENT_NAME_CHARS: usize = 255;
pub const MAX_ATTACHMENT_MIME_CHARS: usize = 127;
pub const MAX_IDENTIFIER_CHARS: usize = 128;

fn attachment_id(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|s| {
            s.strip_prefix("att_").is_some_and(|suffix| {
                suffix.len() == 32
                    && suffix
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            })
        })
        .ok_or_else(|| "invalid attachment_id".into())
}

fn name(value: &Value) -> Result<&str, String> {
    let s = value
        .as_str()
        .ok_or("attachment name must be a string")?
        .trim();
    if matches!(s, "" | "." | "..")
        || s.contains(['/', '\\', '\0', '\n', '\r'])
        || s.chars().count() > MAX_ATTACHMENT_NAME_CHARS
    {
        return Err("attachment name must be a bounded basename".into());
    }
    Ok(s)
}

fn mime_part(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
}
fn mime(value: &Value) -> Result<String, String> {
    let s = value
        .as_str()
        .ok_or("attachment mime must be a string")?
        .trim();
    if s.len() > MAX_ATTACHMENT_MIME_CHARS
        || !s
            .split_once('/')
            .is_some_and(|(left, right)| mime_part(left) && mime_part(right))
    {
        return Err("attachment mime is invalid".into());
    }
    Ok(s.to_ascii_lowercase())
}

fn safe_manifest_entry(value: &Value) -> Result<Value, String> {
    const FIELDS: [&str; 5] = ["attachment_id", "kind", "mime", "name", "size"];
    let map = value
        .as_object()
        .ok_or("each attachment manifest entry must be an object")?;
    let unknown: Vec<_> = map
        .keys()
        .map(String::as_str)
        .filter(|k| !FIELDS.contains(k))
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "attachment manifest has unknown fields: {}",
            unknown.join(", ")
        ));
    }
    let missing: Vec<_> = FIELDS
        .into_iter()
        .filter(|k| !map.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "attachment manifest is missing fields: {}",
            missing.join(", ")
        ));
    }
    let size = value["size"]
        .as_u64()
        .filter(|n| (1..=MAX_ATTACHMENT_BYTES).contains(n))
        .ok_or("attachment size is outside the per-file limit")?;
    let kind = value["kind"]
        .as_str()
        .filter(|k| matches!(*k, "image" | "pdf" | "file"))
        .ok_or("attachment kind must be image, pdf, or file")?;
    let mime = mime(&value["mime"])?;
    if kind == "image" && !mime.starts_with("image/") {
        return Err("image attachments require an image MIME type".into());
    }
    if kind == "pdf" && mime != "application/pdf" {
        return Err("PDF attachments require application/pdf".into());
    }
    Ok(
        json!({"attachment_id":attachment_id(&value["attachment_id"])?,"kind":kind,"name":name(&value["name"])?,"size":size,"mime":mime}),
    )
}

fn validate(value: &Value, task: bool) -> Result<Vec<Value>, String> {
    let (label, count, cap, duplicate, excess) = if task {
        (
            "task attachments",
            MAX_TASK_ATTACHMENTS,
            MAX_TASK_ATTACHMENT_BYTES,
            "task attachment ids must be unique",
            "task attachments exceed the aggregate byte limit",
        )
    } else {
        (
            "attachments",
            MAX_ATTACHMENTS_PER_MESSAGE,
            MAX_MESSAGE_ATTACHMENT_BYTES,
            "attachment ids must be unique within one message",
            "attachments exceed the per-message total size limit",
        )
    };
    let list = value
        .as_array()
        .ok_or_else(|| format!("{label} must be a list"))?;
    if list.len() > count {
        return Err(format!("{label} must contain at most {count} entries"));
    }
    let normalized = list
        .iter()
        .map(safe_manifest_entry)
        .collect::<Result<Vec<_>, _>>()?;
    let mut ids = HashSet::new();
    let mut total = 0;
    for entry in &normalized {
        if !ids.insert(entry["attachment_id"].as_str().unwrap()) {
            return Err(duplicate.into());
        }
        total += entry["size"].as_u64().unwrap();
    }
    if total > cap {
        return Err(excess.into());
    }
    Ok(normalized)
}
pub fn validate_manifest(value: &Value) -> Result<Vec<Value>, String> {
    validate(value, false)
}
pub fn validate_task_manifest(value: &Value) -> Result<Vec<Value>, String> {
    validate(value, true)
}

/// Exact for ASCII. Non-ASCII search currently uses lowercase only, without NFKD.
pub fn fold_catalog_text(value: &str) -> String {
    value.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(i: usize, size: u64) -> Value {
        json!({"attachment_id":format!("att_{i:032x}"),"kind":"image","name":" 写真.png ","size":size,"mime":" IMAGE/PNG "})
    }
    #[test]
    fn normalizes_without_mutating() {
        let input = json!([file(1, MAX_ATTACHMENT_BYTES)]);
        let checked = validate_manifest(&input).unwrap();
        assert_eq!(checked[0]["name"], "写真.png");
        assert_eq!(checked[0]["mime"], "image/png");
        assert_eq!(input[0]["name"], " 写真.png ");
        assert!(validate_manifest(&json!([])).unwrap().is_empty());
        assert_eq!(fold_catalog_text("Name.TXT"), "name.txt");
    }
    #[test]
    fn rejects_unknown_missing_and_invalid_metadata() {
        let mut f = file(1, 1);
        f.as_object_mut().unwrap().remove("name");
        assert!(validate_manifest(&json!([f])).is_err());
        for (key, v) in [
            ("size", json!(true)),
            ("size", json!(0)),
            ("size", json!(1.0)),
            ("size", json!(MAX_ATTACHMENT_BYTES + 1)),
            ("mime", json!("text/plain")),
            ("mime", json!("image/a/b")),
            ("mime", json!("image/jpeg;x")),
            ("kind", json!("pdf")),
            ("attachment_id", json!(format!("att_{}", "A".repeat(32)))),
            ("extra", Value::Null),
            ("name", json!("../pic")),
            ("name", json!("a\\b")),
            ("name", json!("..")),
            ("name", json!("a\nb")),
            ("name", json!("字".repeat(256))),
        ] {
            let mut bad = file(1, 1);
            bad[key] = v;
            assert!(validate_manifest(&json!([bad])).is_err(), "{key}");
        }
        let mut pdf = file(1, 1);
        pdf["kind"] = "pdf".into();
        pdf["mime"] = "application/pdf".into();
        pdf["name"] = "字".repeat(255).into();
        assert!(validate_manifest(&json!([pdf])).is_ok());
    }
    #[test]
    fn per_message_and_task_budgets_are_distinct() {
        let batch = |count: usize, size| Value::Array((0..count).map(|i| file(i, size)).collect());
        assert!(validate_manifest(&batch(8, 1)).is_ok());
        assert!(validate_manifest(&batch(9, 1)).is_err());
        assert!(validate_task_manifest(&batch(16, 1)).is_ok());
        assert!(validate_task_manifest(&batch(17, 1)).is_err());
        assert!(validate_manifest(&batch(2, 12_500_000)).is_ok());
        assert!(validate_manifest(&batch(2, 12_500_001)).is_err());
        assert!(validate_task_manifest(&batch(4, 12_500_000)).is_ok());
        assert!(validate_task_manifest(&batch(4, 12_500_001)).is_err());
        let dup = json!([file(2, 1), file(2, 2)]);
        assert!(validate_manifest(&dup).is_err());
        assert!(validate_task_manifest(&dup).is_err());
    }
}
