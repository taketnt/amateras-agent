//! Shared character rules and terminal control sequence handling.
use std::borrow::Cow;

// Python int accepts decimal digits from other scripts, including full-width
// input. Each decimal block contains the ten consecutive values 0 through 9.
pub(crate) fn decimal(c: char) -> Option<usize> {
    if c.is_ascii() {
        return c.to_digit(10).map(|v| v as usize);
    }
    const ZEROES: &[u32] = &[
        0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6,
        0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0,
        0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x11f50, 0x16a60,
        0x16ac0, 0x16b50, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0,
        0x1e950, 0x1fbf0,
    ];
    let n = u32::from(c);
    let i = ZEROES.partition_point(|&z| z <= n);
    let digit = n - ZEROES[i.checked_sub(1)?];
    (digit < 10).then_some(digit as usize)
}

pub(crate) fn whitespace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

fn csi(bytes: &[u8]) -> Option<usize> {
    let mut cursor = 0;
    while matches!(bytes.get(cursor), Some(0x30..=0x3f)) {
        cursor += 1
    }
    while matches!(bytes.get(cursor), Some(0x20..=0x2f)) {
        cursor += 1
    }
    matches!(bytes.get(cursor), Some(0x40..=0x7e)).then_some(cursor + 1)
}

/// A failed search establishes that no later sequence of this type can end.
/// Cache this to avoid rescanning long runs of unterminated escape sequences.
fn string_span(text: &str, stop: &str, bell: bool, exhausted: &mut bool) -> Option<usize> {
    if *exhausted {
        return None;
    }
    for (i, c) in text.char_indices() {
        if bell && c == '\x07' {
            return Some(i + 1);
        }
        if text[i..].starts_with(stop) {
            return Some(i + stop.len());
        }
    }
    *exhausted = true;
    None
}

/// A truncated CSI or control string loses only its introducer. A lone
/// escape, BEL, backspace and other C0 characters are not sequences.
pub fn strip_ansi(text: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let (mut last, mut i) = (0, 0);
    let (mut no_osc, mut no_st, mut no_c1_osc) = (false, false, false);
    while i < text.len() {
        let tail = &text[i..];
        let c = tail.chars().next().unwrap();
        let width = c.len_utf8();
        let rest = &tail[width..];
        let bytes = rest.as_bytes();
        let span = match c {
            '\x1b' => match bytes.first() {
                Some(b'[') => 2 + csi(&bytes[1..]).unwrap_or(0),
                Some(b']') => 2 + string_span(&rest[1..], "\x1b\\", true, &mut no_osc).unwrap_or(0),
                Some(b'P' | b'X' | b'^' | b'_') => {
                    2 + string_span(&rest[1..], "\x1b\\", false, &mut no_st).unwrap_or(0)
                }
                Some(0x20..=0x2f) => {
                    let n = bytes
                        .iter()
                        .take_while(|&&b| (0x20..=0x2f).contains(&b))
                        .count();
                    if matches!(bytes.get(n), Some(0x30..=0x7e)) {
                        n + 2
                    } else {
                        0
                    }
                }
                Some(0x30..=0x7e) => 2,
                _ => 0,
            },
            '\u{9b}' => width + csi(bytes).unwrap_or(0),
            '\u{9d}' => width + string_span(rest, "\u{9c}", true, &mut no_c1_osc).unwrap_or(0),
            '\u{80}'..='\u{9f}' => width,
            _ => 0,
        };
        if span == 0 {
            i += width;
            continue;
        }
        out.push_str(&text[last..i]);
        i += span;
        last = i;
    }
    if last == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[last..]);
    Cow::Owned(out)
}

pub fn sanitize_display_text(text: &str) -> String {
    strip_ansi(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
pub fn strip_unicode_tags(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{e0000}'..='\u{e007f}'))
        .collect()
}
pub fn strip_tool_metadata_text(text: &str) -> String {
    strip_unicode_tags(text)
        .chars()
        .filter(|c| !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .collect()
}
/// Reject ambiguous keys instead of overwriting a sibling field after stripping.
pub fn strip_unicode_tags_deep(
    value: &serde_json::Value,
) -> Result<serde_json::Value, &'static str> {
    use serde_json::Value;
    fn visit(v: &Value, depth: usize) -> Result<Value, &'static str> {
        if depth > 128 {
            return Err("nested tool output too deep");
        }
        Ok(match v {
            Value::String(s) => Value::String(strip_unicode_tags(s)),
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|x| visit(x, depth + 1))
                    .collect::<Result<_, _>>()?,
            ),
            Value::Object(map) => {
                let mut clean = serde_json::Map::new();
                for (key, value) in map {
                    if clean
                        .insert(strip_unicode_tags(key), visit(value, depth + 1)?)
                        .is_some()
                    {
                        return Err("ambiguous tool output fields");
                    }
                }
                Value::Object(clean)
            }
            other => other.clone(),
        })
    }
    visit(value, 0)
}
crate::native::patterns::compiled!(HAS_ESCAPE_PATTERN, r#"[\x1b\x80-\x9f]"#);

crate::native::patterns::compiled!(HAS_CONTROL_PATTERN, r#"[\x00-\x08\x0b-\x1f\x7f-\x9f]"#);

crate::native::patterns::compiled!(CONTROL_CHARS_PATTERN, r#"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]"#);

crate::native::patterns::compiled!(
    BIDI_CONTROL_PATTERN,
    r#"[\x{202a}-\x{202e}\x{2066}-\x{2069}]"#
);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leaves_clean_and_bare_controls_alone() {
        assert!(matches!(strip_ansi("日本語\n\t\x07\x1b"), Cow::Borrowed(_)));
        assert_eq!(strip_ansi("x\x1b[12;y\x1b[m!"), "x!");
        assert_eq!(strip_ansi("a\x1b[12"), "a12");
        assert_eq!(strip_ansi("a\x1b]title"), "atitle");
    }
    #[test]
    fn removes_control_strings_and_single_character_escapes() {
        assert_eq!(strip_ansi("a\x1b]title\x07b\x1b]two\x1b\\c"), "abc");
        assert_eq!(strip_ansi("日本\u{9d}x\u{9c}語\u{9b}7m!\u{81}"), "日本語!");
        for code in ['P', 'X', '^', '_'] {
            assert_eq!(strip_ansi(&format!("a\x1b{code}x\x07y\x1b\\z")), "az");
        }
        assert_eq!(strip_ansi("a\x1b(Bb\x1b7c"), "abc");
    }
}
