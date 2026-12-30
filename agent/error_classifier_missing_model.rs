//! Model lookup signals shared by the classifier and delegation notifications.
pub const MODEL_NOT_FOUND_PATTERNS: &[&str] = &[
    "is not a valid model",
    "invalid model",
    "model not found",
    "model_not_found",
    "does not exist",
    "no such model",
    "unknown model",
    "unsupported model",
    "no endpoints found that support tool use",
    "openrouter catalog",
    "is no longer free",
];

pub fn names_missing_model(text: &str) -> bool {
    if MODEL_NOT_FOUND_PATTERNS.iter().any(|p| text.contains(*p)) {
        return true;
    }
    let quote = |c: char| matches!(c, '\'' | '"' | '\u{60}');
    text.match_indices("model").any(|(i, _)| {
        if text[..i]
            .chars()
            .next_back()
            .is_some_and(|c| c == '_' || c.is_alphanumeric())
        {
            return false;
        }
        let after = &text[i + 5..];
        if !after.starts_with(char::is_whitespace) {
            return false;
        }
        let Some(name) = after.trim_start().strip_prefix(quote) else {
            return false;
        };
        let Some((name, rest)) = name.split_once(quote) else {
            return false;
        };
        if name.is_empty() || !rest.starts_with(char::is_whitespace) {
            return false;
        }
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix("was")
            .filter(|v| v.starts_with(char::is_whitespace))
            .unwrap_or(rest)
            .trim_start();
        rest.strip_prefix("not").is_some_and(|v| {
            v.starts_with(char::is_whitespace) && v.trim_start().starts_with("found")
        })
    })
}

#[test]
fn quoted_names_require_a_word_boundary_and_nonempty_name() {
    for phrase in MODEL_NOT_FOUND_PATTERNS {
        assert!(names_missing_model(phrase));
    }
    for text in [
        "model 'x' was not found",
        "a model\t\"abc\" not  found.",
        "model `x` not found",
    ] {
        assert!(names_missing_model(text));
    }
    for text in [
        "submodel 'x' not found",
        "model '' not found",
        "model 'x'was not found",
        "model 'x' was found",
    ] {
        assert!(!names_missing_model(text));
    }
}
