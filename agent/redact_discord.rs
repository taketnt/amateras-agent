fn segment(s: &str) -> bool {
    s.bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
pub fn matches(word: &str) -> bool {
    if let Some(t) = word.strip_prefix("mfa.") {
        return t.len() == 84 && segment(t);
    }
    let mut parts = word.split('.');
    let (Some(head), Some(stamp), Some(sig), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if !(23..=28).contains(&head.len())
        || !(6..=7).contains(&stamp.len())
        || sig.len() < 27
        || ![head, stamp, sig].into_iter().all(segment)
    {
        return false;
    }
    let mut value = head.replace('-', "+").replace('_', "/");
    while value.len() % 4 != 0 {
        value.push('=')
    }
    crate::gateway::hosted_room_attachments::decode_content_base64(&value)
        .is_ok_and(|d| (17..=20).contains(&d.len()) && d.iter().all(u8::is_ascii_digit))
}

use crate::native::pyre::pattern;

const TAIL: &str = r"(?![A-Za-z0-9_-]|\.[A-Za-z0-9_-])";
pattern!(
    DISCORD_TOKEN_RE,
    format!(
        r"(?=(mfa\.[A-Za-z0-9_-]{{84}}){TAIL})|(?=([MNO][A-Za-z0-9_-]{{22,27}}\.[A-Za-z0-9_-]{{6,7}}\.[A-Za-z0-9_-]{{27,}}){TAIL})"
    )
);
// Escape spellings whose last character is a letter or digit glued to what follows.
pattern!(
    ESCAPE_TAIL_RE,
    r"(?:\\[nrtbf]|\\x[0-9A-Fa-f]{2}|%[0-9A-Fa-f]{2}|\\u[0-9A-Fa-f]{4}|(?:\x1b|\\x1b|\\033|\\e)\[[0-9;]*m)\Z"
);

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')
}

/// `mfa.` has no id to decode, so it needs a word boundary or an escape spelling on its left.
fn mfa_left_ok(text: &str, start: usize) -> bool {
    if start == 0 || !text[..start].chars().next_back().is_some_and(token_char) {
        return true;
    }
    // search(text, max(0, start - 12), start): twelve characters back, the string ending at start.
    let window = text[..start]
        .char_indices()
        .rev()
        .nth(11)
        .map_or(0, |(i, _)| i);
    ESCAPE_TAIL_RE.search_from(&text[..start], window).is_some()
}

/// Python's `base64.urlsafe_b64decode` of a `[A-Za-z0-9_-]` run padded to a multiple of four.
fn urlsafe_b64decode(head: &str) -> Option<Vec<u8>> {
    if head.len() % 4 == 1 {
        return None; // one character past a multiple of four cannot encode a byte
    }
    let mut out = Vec::with_capacity(head.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for b in head.bytes() {
        let n = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(n);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// True when `candidate` carries a real Discord user id, not just the token shape.
fn is_discord_token(candidate: &str) -> bool {
    let head = candidate.split('.').next().unwrap_or_default();
    urlsafe_b64decode(head).is_some_and(|decoded| {
        !decoded.is_empty()
            && decoded.iter().all(u8::is_ascii_digit)
            && (17..=20).contains(&decoded.len())
    })
}

pub fn redact_discord_tokens(text: &str, mask_fn: impl Fn(&str) -> String) -> String {
    let mut parts = String::new();
    let mut pos = 0;
    let mut changed = false;
    for m in DISCORD_TOKEN_RE.finditer(text) {
        let mfa = m.group(1).is_some();
        let (token, start) = if mfa {
            (m.group(1).unwrap_or_default(), m.start_of(1).unwrap_or(0))
        } else {
            (m.group(2).unwrap_or_default(), m.start_of(2).unwrap_or(0))
        };
        if start < pos
            || !(if mfa {
                mfa_left_ok(text, start)
            } else {
                is_discord_token(token)
            })
        {
            continue;
        }
        parts.push_str(&text[pos..start]);
        parts.push_str(&mask_fn(token));
        changed = true;
        pos = start + token.len();
    }
    if !changed {
        return text.to_owned();
    }
    parts.push_str(&text[pos..]);
    parts
}

#[cfg(test)]
mod upstream_discord_tests {
    use super::*;

    fn id_segment(id: &str) -> String {
        // urlsafe base64 of the ASCII id, padding stripped
        let raw = crate::native::base64::encode(id.as_bytes());
        raw.trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_")
    }

    #[test]
    fn snowflake_heads_and_mfa_boundaries() {
        let head = id_segment("123456789012345678");
        let token = format!("{head}.GhIjKl.{}", "a".repeat(27));
        let mask = |t: &str| format!("<{}>", t.len());
        assert_eq!(
            redact_discord_tokens(&format!("x {token}. end"), mask),
            format!("x <{}>. end", token.len())
        );
        assert_eq!(
            redact_discord_tokens(&format!("{token}.foo"), mask),
            format!("{token}.foo")
        );
        let camel = format!("SomeVeryLongClassNameHere.Config.{}", "A".repeat(27));
        assert_eq!(redact_discord_tokens(&camel, mask), camel);
        let mfa = format!("mfa.{}", "z".repeat(84));
        assert_eq!(redact_discord_tokens(&format!("\\n{mfa}"), mask), "\\n<88>");
        assert_eq!(redact_discord_tokens(&format!("%0A{mfa}"), mask), "%0A<88>");
        assert_eq!(
            redact_discord_tokens(&format!("am{mfa}"), mask),
            format!("am{mfa}")
        );
        assert_eq!(
            redact_discord_tokens("mfa.verify_totp_code_for_user", mask),
            "mfa.verify_totp_code_for_user"
        );
        assert!(urlsafe_b64decode("AAAAA").is_none());
    }
}
