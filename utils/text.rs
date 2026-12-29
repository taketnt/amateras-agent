//! Remove ECMA-48 control sequences from subprocess output.
use std::borrow::Cow;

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
