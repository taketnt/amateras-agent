//! Emoji-presentation bases and the hidden variation-selector matcher for
//! `approval::detection::patterns`.
use crate::native::pyre::pattern;

pub const EMOJI_RANGE: &str = r"\U0001F000-\U0001FAFF\u2600-\u27BF";
pub const EMOJI_PRESENTATION_BASES: &str = r"\u00a9\u00ae\u203c\u2049\u2122\u2139\u2194-\u2199\u21a9\u21aa\u231a\u231b\u2328\u23cf\u23e9-\u23f3\u23f8-\u23fa\u24c2\u25aa\u25ab\u25b6\u25c0\u25fb-\u25fe\u2934\u2935\u2b05-\u2b07\u2b1b\u2b1c\u2b50\u2b55\u3030\u303d\u3297\u3299";

// A selector after an emoji-presentation base, or the one of a keycap sequence, is ordinary text.
pattern!(
    pub HIDDEN_VARIATION_SELECTOR_RE,
    format!(
        r"(?<![{EMOJI_PRESENTATION_BASES}{EMOJI_RANGE}])(?!(?<=[0-9#*])\ufe0f\u20e3)[\ufe00-\ufe0f\U000e0100-\U000e01ef]"
    )
);

/// Byte offsets of the `HIDDEN_VARIATION_SELECTOR_RE` matches in `text`.
pub fn hidden_variation_selectors(text: &str) -> Vec<usize> {
    HIDDEN_VARIATION_SELECTOR_RE
        .finditer(text)
        .iter()
        .map(|m| m.start())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_outside_emoji_and_keycaps_are_hidden() {
        assert_eq!(hidden_variation_selectors("rm\u{fe0f} -rf"), vec![2]);
        assert!(hidden_variation_selectors("\u{2764}\u{fe0f} ok").is_empty());
        assert!(hidden_variation_selectors("\u{1f600}\u{fe0e}").is_empty());
        assert!(hidden_variation_selectors("1\u{fe0f}\u{20e3}").is_empty());
        assert_eq!(hidden_variation_selectors("1\u{fe0f}x"), vec![1]);
        assert_eq!(hidden_variation_selectors("a\u{e0100}"), vec![1]);
    }
}
