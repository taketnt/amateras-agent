use super::as_read::{as_read_checked as as_read, Hide};
fn devtools_id(id: &str) -> bool {
    let valid = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
    (id.len() == 32 && valid(id))
        || (id.len() == 36
            && id.split('-').map(str::len).eq([8, 4, 4, 4, 12])
            && id.split('-').all(valid))
}
fn is_devtools(before: &str, segment: &str) -> bool {
    let Some((left, kind)) = before.strip_suffix('/').and_then(|s| s.rsplit_once('/')) else {
        return false;
    };
    left.ends_with("/devtools")
        && !kind.is_empty()
        && kind.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        && devtools_id(segment)
}
pub fn mask_cdp_path_tokens(text: &str) -> String {
    let mut out = String::new();
    let mut start = 0;
    for (i, c) in text.char_indices().chain([(text.len(), '\n')]) {
        if c.is_whitespace() || "/?#'\"<>".contains(c) {
            let before = &text[..start];
            let segment = &text[start..i];
            if before.ends_with('/')
                && !before.ends_with("://")
                && segment.chars().count() >= 32
                && !is_devtools(before, segment)
            {
                out.push_str("***")
            } else {
                out.push_str(segment)
            }
            if i < text.len() {
                out.push(c)
            }
            start = i + c.len_utf8();
        }
    }
    out
}
/// A loggable endpoint, never a URL for navigation. Remove all userinfo and query contents.
pub fn redact_cdp_url(value: &str, hide: &Hide<'_>) -> Result<String, &'static str> {
    if value.is_empty() {
        return Ok(String::new());
    }
    if value
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\' || super::as_read::invisible(c))
    {
        return Err("invalid endpoint");
    }
    let (scheme, rest) = value.split_once("://").ok_or("missing endpoint scheme")?;
    if !matches!(scheme, "http" | "https" | "ws" | "wss") {
        return Err("invalid endpoint scheme");
    }
    let body = rest.split(['?', '#']).next().unwrap_or_default();
    let host_end = body.find('/').unwrap_or(body.len());
    let host = body[..host_end].rsplit('@').next().unwrap_or_default();
    if host.is_empty() || host.contains('%') {
        return Err("invalid endpoint host");
    }
    let path = &body[host_end..];
    let path = if path.contains('%') { "/***" } else { path };
    let suffix = if rest != body { "?***" } else { "" };
    let text = mask_cdp_path_tokens(&format!("{scheme}://{host}{path}{suffix}"));
    as_read(&text, hide)
}
#[test]
fn endpoints() {
    let id = "0123456789abcdef0123456789abcdef";
    let input = format!("wss://host/{id}/devtools/page/{id}");
    assert_eq!(
        mask_cdp_path_tokens(&input),
        format!("wss://host/***/devtools/page/{id}")
    );
    assert_eq!(
        redact_cdp_url("https://user:pass@host/a?q=b", &|s| Ok(s.into())).unwrap(),
        "https://host/a?***"
    );
}

#[test]
fn empty_path_component_breaks_devtools_exemption() {
    assert_eq!(
        mask_cdp_path_tokens(&format!("/devtools/page//{}", "a".repeat(32))),
        "/devtools/page//***"
    );
}
