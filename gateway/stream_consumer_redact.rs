//! Conservative streaming boundary and mandatory host egress redaction.
pub fn redact_to_fixpoint(input: &str, redact: &dyn Fn(&str) -> String) -> String {
    let mut value = input.to_owned();
    for _ in 0..4 {
        let again = redact(&value);
        if again == value {
            return value;
        }
        value = again;
    }
    value
}
/// UTF-8 boundary before a still-open label, key block or token.
pub fn settled_end(text: &str) -> usize {
    let line = text.rfind('\n').map_or(0, |p| p + 1);
    let mut end = text
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(p, c)| p + c.len_utf8());
    let lower = text[line..].to_ascii_lowercase();
    if [
        "key",
        "token",
        "secret",
        "passwd",
        "password",
        "passphrase",
        "credential",
        "auth",
        "cookie",
        "bearer",
        "signature",
        "pwd",
        "private-lines:",
        "-----begin",
        "https://",
        "http://",
    ]
    .iter()
    .any(|k| lower.contains(*k))
    {
        end = line;
    }
    if let Some(open) = text.rfind("-----BEGIN") {
        if !text[open..].contains("-----END") {
            end = end.min(open);
        }
    }
    if let Some(open) = text.rfind("Private-Lines:") {
        if !text[open..].contains("Private-MAC:") {
            end = end.min(open);
        }
    }
    end
}
pub fn redact_settled(
    text: &str,
    prefix: &str,
    done: bool,
    redact: &dyn Fn(&str) -> String,
) -> (String, usize) {
    let end = if done { text.len() } else { settled_end(text) };
    let mut output = redact_to_fixpoint(&text[..end], redact);
    if !done && !output.starts_with(prefix) {
        return (prefix.to_owned(), prefix.len());
    }
    let settled = output.len();
    output.push_str(&text[end..]);
    (output, settled)
}

pub const ORDERED_UNANCHORED_LITERALS: &[&str] =
    &["eyJ", "LS0tLS1CRUdJTi", "AGE-SECRET-KEY-1", "mfa."];

pub const LABEL_MAX: usize = 256;
