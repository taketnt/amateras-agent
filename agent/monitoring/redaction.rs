//! No raw log messages, user identifiers, endpoints or exception bodies are exported.
use sha2::{Digest, Sha256};
pub const UNAVAILABLE: &str = "[redacted]";
pub fn safe_instance_id(raw: &str) -> String {
    let text = if raw.is_empty() { "unknown" } else { raw };
    let hex = format!("{:x}", Sha256::digest(text.as_bytes()));
    format!("sha256:{}", &hex[..24])
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}
pub fn redact_for_export(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if raw.chars().any(char::is_control)
        || [
            "bearer ",
            "password",
            "api_key",
            "api-key",
            "authorization",
            "secret",
            "token",
            "sk-",
            "-----begin",
            "cookie",
            "=",
        ]
        .iter()
        .any(|s| lower.contains(*s))
    {
        return UNAVAILABLE.into();
    }
    if raw.contains('@') {
        return "[email]".into();
    }
    if raw.contains("://") {
        return "[url]".into();
    }
    if raw.split_whitespace().any(uuid) {
        return "[id]".into();
    }
    if raw.bytes().filter(u8::is_ascii_digit).count() >= 6 {
        return "[phone]".into();
    }
    if raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    {
        raw.into()
    } else {
        UNAVAILABLE.into()
    }
}
pub fn redact_bounded(raw: &str, limit: usize, empty: &str) -> String {
    let clean = redact_for_export(raw);
    let text = if clean.is_empty() { empty } else { &clean };
    text.chars().take(limit).collect()
}
pub fn version(raw: &str) -> &str {
    if raw.len() <= 64
        && raw
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && redact_for_export(raw) == raw
    {
        raw
    } else {
        "unknown"
    }
}

#[test]
fn six_digit_contacts_are_masked_before_truncation() {
    assert_eq!(redact_for_export("123456"), "[phone]");
    assert_eq!(redact_bounded("123-456", 4, ""), "[pho");
}
