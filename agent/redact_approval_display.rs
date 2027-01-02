//! Approval-prompt display sanitizer: make hidden content in a command string visible.
//! Presentation only. Never use this copy as an allowlist key or as executable text.
use crate::native::pyre::{pattern, Flags, Match, NONE};
use std::sync::LazyLock;

// Code points that render as nothing or as a line break become visible escapes: every control,
// format, private-use, unassigned and surrogate code point (category C*, except tab/newline),
// line and paragraph separators (Zl/Zp), and blank-rendering marks/letters in other categories.
// Padding that pushes the tail off screen (space runs, whitespace-only lines) collapses to a marker.
pattern!(APPROVAL_NON_ASCII_RE, r"[^\x20-\x7e\t\n]+");

fn approval_blank_glyph(ch: char) -> bool {
    matches!(
        ch,
        '\u{034f}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{17b4}'
            | '\u{17b5}'
            | '\u{180b}'
            | '\u{180c}'
            | '\u{180d}'
            | '\u{180f}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{ffa0}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{e0100}'..='\u{e01ef}'
    )
}

const APPROVAL_SPACE: &str = r"[ \t\u00a0\u1680\u2000-\u200a\u202f\u205f\u3000]";
// Mid-line runs (after visible text) of 21+, or line-leading runs past any sane indentation.
pattern!(
    APPROVAL_PAD_RE,
    format!(r"(?<=\S){APPROVAL_SPACE}{{21,}}|(?m:^){APPROVAL_SPACE}{{65,}}")
);
// 3+ consecutive blank or whitespace-only lines; the match ends at a newline so the next line keeps its indent.
pattern!(
    APPROVAL_BLANK_RE,
    format!(r"\n(?:{APPROVAL_SPACE}*\n){{3,}}")
);
pattern!(
    APPROVAL_SAME_CHAR_RUN_RE,
    r"(.)\1*",
    Flags {
        dotall: true,
        ..NONE
    }
);

// Prose mode surfaces only what can hide or reorder text: controls, bidi embeddings/overrides/
// isolates, line/paragraph separators and padding.
fn prose_bidi_control(ch: char) -> bool {
    matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `unicodedata.category` for the classes this module tests, from the Unicode tables of the
/// regex engine.
fn category_is(ch: char, class: &str) -> bool {
    static CLASSES: LazyLock<[(&str, fancy_regex::Regex); 4]> = LazyLock::new(|| {
        ["Cc", "C", "Zl", "Zp"].map(|name| {
            let re = fancy_regex::Regex::new(&format!(r"\A\p{{{name}}}\z")).expect("category");
            (name, re)
        })
    });
    let mut buf = [0; 4];
    CLASSES
        .iter()
        .find(|(name, _)| *name == class)
        .is_some_and(|(_, re)| re.is_match(ch.encode_utf8(&mut buf)).unwrap_or(false))
}

/// Python's `str.encode("unicode_escape")` of one non-ASCII or control character.
fn unicode_escape(ch: char) -> String {
    match ch {
        '\t' => r"\t".into(),
        '\n' => r"\n".into(),
        '\r' => r"\r".into(),
        '\\' => r"\\".into(),
        c if (c as u32) < 0x20 || (0x7f..0x100).contains(&(c as u32)) => {
            format!(r"\x{:02x}", c as u32)
        }
        c if (c as u32) < 0x80 => c.to_string(),
        c if (c as u32) < 0x10000 => format!(r"\u{:04x}", c as u32),
        c => format!(r"\U{:08x}", c as u32),
    }
}

/// Escape the invisible code points of a non-ASCII run; 4+ repeats of one show once with their count.
fn escape_approval_run(run: &str, prose: bool) -> String {
    let one = |m: &Match<'_>| -> String {
        let whole = m.all();
        let ch = whole.chars().next().unwrap_or_default();
        let n = whole.chars().count();
        let hidden = if prose {
            category_is(ch, "Cc")
                || category_is(ch, "Zl")
                || category_is(ch, "Zp")
                || prose_bidi_control(ch)
        } else {
            approval_blank_glyph(ch)
                || category_is(ch, "C")
                || category_is(ch, "Zl")
                || category_is(ch, "Zp")
        };
        if !hidden {
            return whole.to_owned();
        }
        let esc = unicode_escape(ch);
        if n >= 4 {
            format!("⟨{esc} ×{n}⟩")
        } else {
            esc.repeat(n)
        }
    };
    APPROVAL_SAME_CHAR_RUN_RE.sub(run, one).into_owned()
}

/// Make hidden content in an approval-prompt string visible; clean text comes back unchanged.
///
/// Display-only: the executed command, smart assessment and allowlist keys never see this copy.
/// `prose` is the lighter pass for question text.
pub fn sanitize_command_for_display(text: &str, prose: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let out = APPROVAL_NON_ASCII_RE.sub(text, |m| escape_approval_run(m.all(), prose));
    let out = APPROVAL_BLANK_RE.sub(&out, |m| {
        format!("\n⟨+{} blank lines⟩\n", m.all().matches('\n').count() - 1)
    });
    APPROVAL_PAD_RE
        .sub(&out, |m| {
            format!(" ⟨+{} whitespace chars⟩ ", m.all().chars().count())
        })
        .into_owned()
}

#[cfg(test)]
mod upstream_display_tests {
    use super::*;

    #[test]
    fn hidden_code_points_become_visible() {
        assert_eq!(sanitize_command_for_display("", false), "");
        assert_eq!(sanitize_command_for_display("ls\r-la", false), r"ls\r-la");
        assert_eq!(
            sanitize_command_for_display("a\u{e0101}\u{fe0f}\u{10ffff}b", false),
            r"a\U000e0101\ufe0f\U0010ffffb"
        );
        assert_eq!(sanitize_command_for_display("a\u{85}b", false), r"a\x85b");
        // Prose keeps joiners, selectors and private use; bidi controls still show.
        assert_eq!(
            sanitize_command_for_display("a\u{fe0f}\u{e000}\u{2067}", true),
            "a\u{fe0f}\u{e000}\\u2067"
        );
        assert_eq!(
            sanitize_command_for_display(&format!("{}x", " ".repeat(65)), false),
            " ⟨+65 whitespace chars⟩ x"
        );
        assert_eq!(
            sanitize_command_for_display("a\n \n\t\n\n  b", false),
            "a\n⟨+3 blank lines⟩\n  b"
        );
        assert_eq!(sanitize_command_for_display("日本語 é", false), "日本語 é");
    }
}
