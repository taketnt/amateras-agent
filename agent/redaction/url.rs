//! Local, scope-bound URL checks. The caller supplies values for this profile only.
use super::prefix_matcher::mask_prefixes;

pub fn reads_as_words(token: &str) -> bool {
    let Some(body) = token.strip_prefix("sk-") else {
        return false;
    };
    let mut words = 0;
    let mut long_word = false;
    for word in body.split(['-', '_', '.']).filter(|s| !s.is_empty()) {
        if (2..=20).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_lowercase()) {
            long_word |= word.len() >= 3;
        } else if !(2..=4).contains(&word.len()) || !word.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        words += 1;
    }
    words >= 2 && long_word
}
pub fn slug_body(token: &str, after: Option<char>) -> bool {
    let Some((base, ext)) = token.rsplit_once('.') else {
        return reads_as_words(token);
    };
    !base.contains('.')
        && matches!(after, None | Some('/' | '?' | '#'))
        && (1..=5).contains(&ext.len())
        && ext
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
        && reads_as_words(base)
}
fn fold(value: &str) -> String {
    super::gates::fold(value)
        .replace(['-', '_', '.'], "")
        .replace('ß', "ss")
}
fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut iter = text.bytes();
    while let Some(b) = iter.next() {
        if b == b'%' {
            let high = (iter.next()? as char).to_digit(16)?;
            let low = (iter.next()? as char).to_digit(16)?;
            bytes.push((high * 16 + low) as u8);
        } else {
            bytes.push(b)
        }
    }
    String::from_utf8(bytes).ok()
}
fn suspicious(text: &str, held: &[String], prefixes: &[&str]) -> bool {
    if text
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\' || super::as_read::invisible(c))
    {
        return true;
    }
    let Some((scheme, rest)) = text.split_once("://") else {
        return true;
    };
    if !matches!(scheme, "https" | "http" | "ws" | "wss") {
        return true;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() || host.contains('@') {
        return true;
    }
    if !matches!(mask_prefixes(text,prefixes),Ok(v) if v==text) {
        return true;
    }
    let low = fold(text);
    if [
        "apikey=",
        "token=",
        "authorization=",
        "password=",
        "secret=",
        "signature=",
        "credential=",
        "key=",
        "sig=",
    ]
    .iter()
    .any(|k| low.contains(*k))
    {
        return true;
    }
    for value in held {
        if value.is_empty() || text.contains(value.as_str()) {
            return true;
        }
        let key = fold(value);
        if !key.is_empty() && low.contains(key.as_str()) {
            return true;
        }
        if key.len() >= 12
            && key
                .as_bytes()
                .windows(12)
                .any(|part| low.as_bytes().windows(12).any(|s| s == part))
        {
            return true;
        }
    }
    false
}
/// Strict mode refuses ambiguous word-like key slugs as well as malformed encodings.
pub fn url_carries_secret(url: &str, held: &[String], plugin_prefixes: &[&str]) -> bool {
    if url.len() > 65536
        || held
            .iter()
            .try_fold(0usize, |n, v| n.checked_add(v.len()))
            .is_none_or(|size| size.saturating_mul(url.len()) > 64_000_000)
    {
        return true;
    }
    let mut form = url.to_string();
    for _ in 0..5 {
        if suspicious(&form, held, plugin_prefixes) {
            return true;
        }
        if !form.contains('%') {
            return false;
        }
        let Some(decoded) = decode(&form) else {
            return true;
        };
        form = decoded;
    }
    true
}
#[test]
fn percent_layers() {
    assert!(url_carries_secret(
        "https://host/ghp%255F1234567890",
        &[],
        &[]
    ));
    assert!(url_carries_secret("https://host/%", &[], &[]));
    assert!(!url_carries_secret("https://host/doc", &[], &[]));
    assert!(slug_body("sk-news-report.html", None));
}

pub const MIN_HELD_CHARS: usize = 8;
pub const HELD_WINDOW: usize = 12;
