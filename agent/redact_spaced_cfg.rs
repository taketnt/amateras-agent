use regex_lite::Regex;
use std::sync::LazyLock;
pub fn mask(line: &str) -> String {
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b[a-z0-9_.-]*(?:api[ ._-]?key|token|secret|passwd|password|credential|auth|private[ ._-]?key|authorization|client[ ._-]?secret|passphrase)["']?[ \t]*(?:[:=]|[ \t])[ \t]*"#).expect("secret assignment")
    });
    if let Some(m) = KEY.find(line) {
        let (label, rest) = line.split_at(m.end());
        let value = rest.trim().trim_matches(['\'', '"']);
        if !value.is_empty()
            && !super::redact_headers::reference(value)
            && !matches!(value, "null" | "true" | "false" | "none" | "***")
        {
            return format!("{label}***");
        }
    }
    line.into()
}

pub const ORDERED_CODE_KEYWORDS: &[&str] = &["none", "null", "true", "false", "nil", "undefined"];
