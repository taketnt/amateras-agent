//! Shared CLI input rules for digits, whitespace and terminal paste markers.

// Python int accepts decimal digits from other scripts, including full-width
// input. Each decimal block contains the ten consecutive values 0 through 9.
pub(super) fn decimal(c: char) -> Option<usize> {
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

pub(super) fn normalize_digits(text: &str) -> std::borrow::Cow<'_, str> {
    if text.is_ascii() {
        return std::borrow::Cow::Borrowed(text);
    }
    text.chars()
        .map(|c| decimal(c).map_or(c, |d| char::from(b'0' + d as u8)))
        .collect::<String>()
        .into()
}

pub(super) fn whitespace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

pub(super) fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(whitespace).filter(|word| !word.is_empty())
}

/// Keep empty interior lines, treating CRLF as a single boundary.
pub(super) fn logical_lines(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let Some((i, c)) = text.char_indices().find(|(_, c)| {
            matches!(
                c,
                '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'
                    ..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
            )
        }) else {
            return Some(std::mem::take(&mut text));
        };
        let line = &text[..i];
        text = &text[i + c.len_utf8()..];
        if c == '\r' {
            text = text.strip_prefix('\n').unwrap_or(text);
        }
        Some(line)
    })
}

fn strip_boundary(text: &str, marker: &str, opening: bool) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut previous = 0;
    for (start, _) in text.match_indices(marker) {
        let end = start + marker.len();
        let at_boundary = if opening {
            text[..start]
                .chars()
                .next_back()
                .is_none_or(|c| whitespace(c) || ">:])".contains(c))
        } else {
            text[end..]
                .chars()
                .next()
                .is_none_or(|c| whitespace(c) || "<[():;.,!?".contains(c))
        };
        if at_boundary {
            clean.push_str(&text[previous..start]);
            previous = end;
        }
    }
    clean.push_str(&text[previous..]);
    clean
}

pub fn strip_leaked_bracketed_paste_wrappers(text: &str) -> String {
    let mut clean = text.to_string();
    for wrapper in ["\x1b[200~", "\x1b[201~", "^[[200~", "^[[201~"] {
        clean = clean.replace(wrapper, "");
    }
    for (marker, opening) in [
        ("[200~", true),
        ("[201~", false),
        ("00~", true),
        ("01~", false),
    ] {
        clean = strip_boundary(&clean, marker, opening);
    }
    clean
}

pub fn collapse_repeated_input_artifacts(text: &str, min_repeats: usize) -> &str {
    if text.is_empty() {
        return text;
    }
    let mut rest = text;
    let mut count = 0;
    while let Some(prefix) = rest.strip_suffix("~[[e") {
        count += 1;
        rest = prefix;
    }
    if count < min_repeats {
        return text;
    }
    rest.strip_suffix("[e")
        .or_else(|| rest.strip_suffix('['))
        .unwrap_or(rest)
}

pub fn sanitize_user_prompt_text(text: &str) -> String {
    let clean = strip_leaked_bracketed_paste_wrappers(text);
    collapse_repeated_input_artifacts(&clean, 4).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_wrappers_only_at_the_correct_boundaries() {
        for (raw, expected) in [
            ("\x1b[200~日本語\x1b[201~", "日本語"),
            ("x^[[200~y^[[201~z", "xyz"),
            (":[200~body[201~!", ":body!"),
            ("x00~abc01~y", "x00~abc01~y"),
            ("literal[200~tag[201~inside", "literal[200~tag[201~inside"),
            ("　00~x01~;", "　x;"),
            ("[200~[200~x", "[200~x"),
        ] {
            assert_eq!(sanitize_user_prompt_text(raw), expected);
        }
    }

    #[test]
    fn only_long_trailing_runs_are_collapsed() {
        let run = "~[[e".repeat(4);
        for partial in ["", "[", "[e"] {
            assert_eq!(
                sanitize_user_prompt_text(&format!("文{partial}{run}")),
                "文"
            );
        }
        let short = "~[[e".repeat(3);
        assert_eq!(sanitize_user_prompt_text(&short), short);
        assert_eq!(collapse_repeated_input_artifacts(&short, 3), "");
        let embedded = format!("{run}x");
        assert_eq!(sanitize_user_prompt_text(&embedded), embedded);
    }
}

#[test]
fn separators_preserve_blank_lines_and_word_boundaries() {
    assert_eq!(logical_lines("").count(), 0);
    assert_eq!(
        logical_lines("a\r\n\r\nb\u{85}c\u{2029}").collect::<Vec<_>>(),
        ["a", "", "b", "c"]
    );
    assert_eq!(
        words("　foo\u{1c}\u{1e}bar\u{1f}").collect::<Vec<_>>(),
        ["foo", "bar"]
    );
    for before in [">", ":", "]", ")", "\u{1c}"] {
        for after in ["<", "[", "(", ")", ":", ";", ".", ",", "!", "?", "\u{1f}"] {
            assert_eq!(
                sanitize_user_prompt_text(&format!("{before}[200~日[201~{after}")),
                format!("{before}日{after}")
            );
        }
    }
}
