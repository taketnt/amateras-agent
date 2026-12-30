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

pub fn terminal_subkey_refusal(key: &str, suggestion: Option<&str>) -> String {
    styled_refusal(key, suggestion, super::colors::should_use_color())
}

fn styled_refusal(key: &str, suggestion: Option<&str>, enabled: bool) -> String {
    use super::colors::{render_color, Colors};
    unknown_subkey_refusal(key, suggestion, |text, style| {
        let code = match style {
            Style::Red => Colors::RED,
            Style::Yellow => Colors::YELLOW,
            Style::Dim => Colors::DIM,
        };
        render_color(text, &[code], enabled)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_styles_follow_the_notice_lines() {
        let message = styled_refusal("x", Some("y"), true);
        let lines: Vec<_> = message.lines().collect();
        assert_eq!(lines.len(), 3);
        for (line, code) in lines.iter().zip(["\x1b[31m", "\x1b[33m", "\x1b[2m"]) {
            assert!(line.starts_with(code) && line.ends_with("\x1b[0m"));
        }
        assert_eq!(
            styled_refusal("x", Some(""), false),
            styled_refusal("x", None, false)
        );
        assert!(!styled_refusal("x", None, false).contains('\x1b'));
        assert_eq!(
            terminal_subkey_refusal("x", None),
            styled_refusal("x", None, crate::hermes_cli::colors::should_use_color())
        );
    }

    #[test]
    fn optional_suggestion_is_a_separate_line() {
        let plain = |s: &str, _: Style| s.to_owned();
        assert_eq!(unknown_subkey_refusal("x", None, plain).lines().count(), 2);
        assert!(unknown_subkey_refusal("x", Some("y"), plain).contains("Did you mean: y"));
    }
}
