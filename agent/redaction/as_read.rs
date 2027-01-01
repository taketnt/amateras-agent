use crate::utils::text::strip_ansi;
pub type Hide<'a> = dyn Fn(&str) -> Result<String, &'static str> + 'a;

pub fn invisible(c: char) -> bool {
    matches!(c as u32,0..=8|11|12|14..=31|127..=159|0xad|0x34f|0x61c|0x115f|0x1160|0x17b4|0x17b5|0x180b..=0x180f|0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x206f|0x3164|0xfe00..=0xfe0f|0xfeff|0xffa0|0xfff0..=0xfff8|0xe0000..=0xe0fff)
}
/// Only SGR color escapes are unambiguously presentation-only. Reject cursor rewrites.
pub fn normalize(text: &str) -> Result<String, &'static str> {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x08' || (c == '\r' && !chars.as_str().starts_with('\n')) {
            return Err("ambiguous terminal overwrite");
        }
        if c == '\x1b' || c == '\u{9b}' {
            if c == '\x1b' && chars.next() != Some('[') {
                return Err("unsupported terminal escape");
            }
            if chars.find(|c| !c.is_ascii_digit() && !matches!(*c, ';' | ':')) != Some('m') {
                return Err("unsupported cursor control");
            }
        } else if matches!(c as u32, 0x80..=0x9f) {
            return Err("unsupported control character");
        }
    }
    Ok(strip_ansi(text)
        .chars()
        .filter(|&c| !invisible(c))
        .collect())
}
pub fn as_read(text: &str, hide: &Hide<'_>) -> Result<String, &'static str> {
    let plain = normalize(text)?;
    let mut result = hide(&plain)?;
    for _ in 0..4 {
        let again = hide(&normalize(&result)?)?;
        if again == result {
            return Ok(result);
        }
        result = again;
    }
    Err("masking did not stabilize")
}
pub fn strip_codes(text: &str, hide: &Hide<'_>) -> Result<String, &'static str> {
    as_read(text, hide)
}
#[test]
fn hidden_boundaries() {
    assert_eq!(
        as_read(
            "abc\u{200b}\x1b[31mdef",
            &|s| Ok(s.replace("abcdef", "***"))
        )
        .unwrap(),
        "***"
    );
    assert!(normalize("ab\rc").is_err());
}

/// Render a complete, settled record with a profile-specific secret snapshot.
pub fn redact_record(
    text: &str,
    exact: &super::exact_stream::ExactValueStreamScrubber,
    prefixes: &[&str],
) -> Result<String, &'static str> {
    let plain = exact.redact_exact_values(text)?;
    as_read(&plain, &|s| {
        let exact_text = exact.redact_exact_values(s)?;
        let fields = super::field_dumps::redact_labelled_fields(&exact_text)?;
        super::prefix_matcher::mask_prefixes(&fields, prefixes)
    })
}
#[test]
fn registered_values_are_hidden_after_ansi_normalization() {
    let scrub =
        super::exact_stream::ExactValueStreamScrubber::new(&["abcdEFGH".into()], &[]).unwrap();
    let s = redact_record("result abcd\x1b[32mEFGH", &scrub, &[]).unwrap();
    assert!(!s.contains("abcd"));
    assert!(!s.contains("EFGH"));
}

pub const ORDERED_KEY_BLOCK_CUES: &[&str] = &["PRIVATE KEY", "Private-Lines:"];

pub const ALWAYS_WHOLE_CHARS: usize = 20_000;
pub const MAX_COLUMN: usize = 1_000;
