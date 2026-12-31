use regex_lite::Regex;
use std::sync::LazyLock;
pub fn reference(s: &str) -> bool {
    let s = s.trim();
    let Some(name) = s.strip_prefix('$') else {
        return false;
    };
    let name = if let Some(w) = name.strip_prefix('{') {
        let Some(w) = w.strip_suffix('}') else {
            return false;
        };
        w
    } else {
        name
    };
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
pub fn mask(line: &str) -> String {
    static FIELD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(proxy-authorization|authorization|x-api-key|x-auth-token|x-access-token|api-key|cookie|set-cookie|x-goog-api-key|x-amz-security-token)["']?[ \t]*[:=][ \t]*"#).expect("header names")
    });
    static AUTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(bearer|basic|bot)[ \t]+[A-Za-z0-9._~+/=-]{8,}"#)
            .expect("authorization value")
    });
    if let Some(hit) = FIELD.find(line) {
        let (label, value) = line.split_at(hit.end());
        let value = value.trim().trim_matches(['\'', '"']);
        if !reference(value) && !value.is_empty() {
            return format!("{label}***");
        }
    }
    AUTH.replace_all(line, "$1 ***").into_owned()
}

pub const ORDERED_SECRET_READ_OPERATIONS: &[&str] = &[
    "cat",
    "printenv",
    "op read",
    "op item get",
    "pass show",
    "gopass show",
    "gcloud secrets versions access",
    "gcloud auth print-access-token",
    "gcloud auth print-identity-token",
    "gcloud auth application-default print-access-token",
    "gh auth token",
    "vault kv get",
    "vault read",
    "vault print token",
    "security find-generic-password",
    "security find-internet-password",
    "secret-tool lookup",
];
