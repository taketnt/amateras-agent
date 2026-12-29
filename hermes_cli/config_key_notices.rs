#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Red,
    Yellow,
    Dim,
}

pub fn unknown_subkey_refusal(
    key: &str,
    suggestion: Option<&str>,
    color: impl Fn(&str, Style) -> String,
) -> String {
    let mut lines = vec![color(
        &format!("✗ '{key}' is not a recognized config key — nothing was written."),
        Style::Red,
    )];
    if let Some(name) = suggestion.filter(|s| !s.is_empty()) {
        lines.push(color(&format!("  Did you mean: {name}"), Style::Yellow));
    }
    lines.push(color(
        "  (Custom top-level keys are supported; use --force to write this path anyway.)",
        Style::Dim,
    ));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_suggestion_is_a_separate_line() {
        let plain = |s: &str, _: Style| s.to_owned();
        assert_eq!(unknown_subkey_refusal("x", None, plain).lines().count(), 2);
        assert!(unknown_subkey_refusal("x", Some("y"), plain).contains("Did you mean: y"));
    }
}
