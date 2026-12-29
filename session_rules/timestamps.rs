//! Match the gateway's human-readable and legacy ISO timestamp prefixes.
fn numbered(value: &str, pattern: &[u8]) -> bool {
    value.len() == pattern.len()
        && value.bytes().zip(pattern).all(|(v, p)| {
            if *p == b'#' {
                v.is_ascii_digit()
            } else {
                v == *p
            }
        })
}

fn valid(s: &str) -> bool {
    if let Some((date, rest)) = s.split_once('T') {
        if numbered(date, b"####-##-##") && !rest.is_empty() {
            return true;
        }
    }
    let mut parts = s.splitn(4, ' ');
    let day = parts.next().unwrap_or_default().as_bytes();
    day.len() == 3
        && day[0].is_ascii_uppercase()
        && day[1..].iter().all(u8::is_ascii_lowercase)
        && parts.next().is_some_and(|d| numbered(d, b"####-##-##"))
        && parts.next().is_some_and(|t| numbered(t, b"##:##:##"))
        && parts
            .next()
            .is_none_or(|zone| !zone.is_empty() && !zone.contains(['\r', '\n']))
}

pub fn strip_leading_timestamp_prefixes(mut content: &str) -> &str {
    while let Some((stamp, rest)) = content.strip_prefix('[').and_then(|s| s.split_once(']')) {
        if !valid(stamp) {
            break;
        }
        content = rest.trim_start();
    }
    content
}
