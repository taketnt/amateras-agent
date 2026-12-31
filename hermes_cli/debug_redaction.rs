use crate::agent::redact::Policy;
use regex_lite::Regex;
use std::sync::LazyLock;
pub fn preview(policy: &Policy, input: &str) -> String {
    static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:[\w.+%-]+@[\w.-]+\.[a-z]{2,}|[?#][^\s]+)").expect("debug identifiers")
    });
    let masked = policy.text(input);
    let mut out = PRIVATE.replace_all(&masked, "***").into_owned();
    let mut end = 512_000;
    if out.len() > end {
        while !out.is_char_boundary(end) {
            end -= 1
        }
        out.truncate(end)
    }
    out
}
