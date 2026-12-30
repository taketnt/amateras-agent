//! Match the gateway's human-readable and legacy ISO timestamp prefixes.
use crate::utils::text::{decimal, whitespace};
fn numbered(value: &str, pattern: &[u8]) -> bool {
    value.chars().count() == pattern.len()
        && value.chars().zip(pattern).all(|(v, p)| {
            if *p == b'#' {
                decimal(v).is_some()
            } else {
                v == char::from(*p)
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
        content = rest.trim_start_matches(whitespace);
    }
    content
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn consecutive_prefixes() {
        assert_eq!(
            strip_leading_timestamp_prefixes(
                "[Mon ２０２６-１２-３０ １２:３４:５６ JST]\u{1f}[2026-12-30Tfoo]本文"
            ),
            "本文"
        );
        for bad in [
            "[MON 2026-12-30 12:34:56]",
            "[Mon 2026-12-30 12:34:56 J\rST]",
            " [2026-12-30Tfoo]",
            "[2026-12-30T]",
            "[2026-12-3²Tx]",
        ] {
            assert_eq!(strip_leading_timestamp_prefixes(bad), bad);
        }
    }
}
