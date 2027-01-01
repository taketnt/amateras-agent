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
    let lower =
        crate::agent::redact_control_split::strip_shadow(&text[line..]).to_ascii_lowercase();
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
        "--pass",
        "-p ",
        "-p\t",
        "pw=",
        "sig=",
        "pass:",
        "pass=",
        "private-mac:",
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
    // Phone groups can span whitespace. Do not settle a partial number
    // merely because the current chunk ends in a space or a closing bracket.
    if let Some(at) = lower.rfind('+') {
        if lower[at + 1..]
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'-' | b'(' | b')' | b'\t'))
        {
            end = end.min(line);
        }
    }
    // Evaluate closures only in the part we can actually publish. A
    // footer held in the last token cannot close a block in the preview.
    let head = &text[..end];
    for (start, finish) in [
        ("-----BEGIN", "-----END"),
        ("Private-Lines:", "Private-MAC:"),
    ] {
        if let Some((at, tail)) = head.rsplit_once(start) {
            let closed = tail.split_once(finish).is_some_and(|(_, rest)| {
                finish == "Private-MAC:"
                    || rest
                        .lines()
                        .next()
                        .is_some_and(|line| line.contains("-----"))
            });
            if !closed {
                end = end.min(at.len());
            }
        }
    }
    // A quoted CLI credential may cross a line break. Escaped quotes
    // belong to the value, and cannot release its next line.
    if let Some(at) = open_flag(&text[..end]) {
        end = end.min(at);
    }
    end
}

fn open_flag(text: &str) -> Option<usize> {
    use std::sync::LazyLock;
    static HEAD: LazyLock<regex_lite::Regex> = LazyLock::new(|| {
        regex_lite::Regex::new(
        r#"(?i)(?:^|[ \t\r\n])(?:-p|--?[a-z0-9_-]*(?:key|token|secret|pass|pwd|auth|cookie|credential|sig)[a-z0-9_-]*)(?:[ \t]*=[ \t]*|[ \t]+)(["'])"#
    ).expect("quoted credential flag")
    });
    let mut closed = 0;
    for m in HEAD.find_iter(text) {
        if m.start() < closed {
            continue;
        }
        let quote = text.as_bytes()[m.end() - 1];
        let mut escaped = false;
        let Some(close) = text[m.end()..].bytes().position(|b| {
            if escaped {
                escaped = false;
                false
            } else if b == b'\\' {
                escaped = true;
                false
            } else {
                b == quote
            }
        }) else {
            return Some(m.start());
        };
        closed = m.end() + close + 1;
    }
    None
}
// The index is a UTF-8 byte offset. A long unbroken value must stay
// intact, even if its first byte is outside the normal lookback.
fn lookback(text: &str, upto: usize, done: bool) -> usize {
    let head = &text[..upto];
    let line = head.rfind('\n').map_or(0, |p| p + 1);
    if done {
        return line;
    }
    let Some((lo, _)) = head.char_indices().rev().nth(1023) else {
        return 0;
    };
    if line >= lo {
        line
    } else {
        head[..lo].rfind([' ', '\t']).map_or(0, |p| p + 1)
    }
}

pub fn redact_settled(
    text: &str,
    prefix: &str,
    done: bool,
    redact: &dyn Fn(&str) -> String,
) -> (String, usize) {
    let upto = if text.starts_with(prefix) {
        prefix.len()
    } else {
        0
    };
    let end = if done {
        text.len()
    } else {
        settled_end(text).max(upto)
    };
    if end == upto {
        return (text.to_owned(), end);
    }
    let start = lookback(text, upto, done);
    let masked = redact_to_fixpoint(&text[start..end], redact);
    if !done && !masked.starts_with(&text[start..upto]) {
        // A later chunk changes how an already visible token is masked.
        // Don't publish any suffix before the final reconciliation.
        return (text.to_owned(), upto);
    }
    let mut output = String::with_capacity(start + masked.len() + text.len() - end);
    output.push_str(&text[..start]);
    output.push_str(&masked);
    let n = output.len();
    output.push_str(&text[end..]);
    (output, n)
}

pub const ORDERED_UNANCHORED_LITERALS: &[&str] =
    &["eyJ", "LS0tLS1CRUdJTi", "AGE-SECRET-KEY-1", "mfa."];

pub const LABEL_MAX: usize = 256;
