use super::colors::{color, Colors};
use std::io::{self, IsTerminal, Write};

pub fn print_info(text: &str) {
    println!("{}", color(&format!("  {text}"), &[Colors::DIM]));
}

pub fn print_success(text: &str) {
    println!("{}", color(&format!("✓ {text}"), &[Colors::GREEN]));
}

pub fn print_warning(text: &str) {
    println!("{}", color(&format!("⚠ {text}"), &[Colors::YELLOW]));
}

pub fn print_error(text: &str) {
    println!("{}", color(&format!("✗ {text}"), &[Colors::RED]));
}

pub fn print_header(text: &str) {
    println!("{}", color(&format!("\n  {text}"), &[Colors::YELLOW]));
}

pub fn print_truncated(
    more: Option<usize>,
    hint: &str,
    count_label: impl FnOnce(Option<usize>) -> String,
) {
    let count = count_label(more);
    let suffix = if hint.is_empty() {
        String::new()
    } else {
        format!(" ({hint})")
    };
    print_info(&format!("… {count}{suffix}"));
}

pub fn line_input(prompt: &str) -> io::Result<String> {
    let mut out = io::stdout().lock();
    out.write_all(prompt.as_bytes())?;
    out.flush()?;
    drop(out);
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer)? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(answer.trim_end_matches(['\r', '\n']).to_owned())
}

pub trait Terminal {
    fn masked(&mut self, prompt: &str) -> io::Result<String>;
    fn edited(&mut self, prompt: &str) -> io::Result<String> {
        line_input(prompt)
    }
}

pub fn prompt(
    terminal: &mut impl Terminal,
    question: &str,
    default: Option<&str>,
    password: bool,
) -> io::Result<String> {
    let fallback = default.unwrap_or("");
    let suffix = if fallback.is_empty() || password {
        String::new()
    } else {
        format!(" [{fallback}]")
    };
    let label = color(&format!("  {question}{suffix}: "), &[Colors::YELLOW]);
    let answer = if password {
        terminal.masked(&label)
    } else if io::stdin().is_terminal() && io::stdout().is_terminal() {
        match terminal.edited(&label) {
            Err(e) if !cancelled(e.kind()) => line_input(&label),
            result => result,
        }
    } else {
        line_input(&label)
    };
    match answer {
        Ok(s) => {
            let value = s.trim_matches(super::input_sanitize::whitespace);
            Ok(if value.is_empty() { fallback } else { value }.to_owned())
        }
        Err(e) if cancelled(e.kind()) => {
            println!();
            Ok(String::new())
        }
        Err(e) => Err(e),
    }
}

fn cancelled(kind: io::ErrorKind) -> bool {
    matches!(
        kind,
        io::ErrorKind::Interrupted | io::ErrorKind::UnexpectedEof
    )
}

pub fn prompt_yes_no(
    terminal: &mut impl Terminal,
    question: &str,
    default: bool,
    hint: &str,
    yes_initial: &str,
) -> io::Result<bool> {
    let answer = prompt(terminal, &format!("{question} ({hint})"), None, false)?.to_lowercase();
    let yes = yes_initial
        .trim_matches(super::input_sanitize::whitespace)
        .to_lowercase();
    if answer.is_empty() {
        return Ok(default);
    }
    Ok(answer.starts_with('y') || (!yes.is_empty() && answer.starts_with(&yes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_never_uses_visible_input_or_displays_default() {
        struct Secret;
        impl Terminal for Secret {
            fn masked(&mut self, label: &str) -> io::Result<String> {
                assert!(!label.contains("private"));
                Ok("  ".into())
            }
        }
        assert_eq!(
            prompt(&mut Secret, "Key", Some("private"), true).unwrap(),
            "private"
        );
    }
}

#[test]
fn masked_input_trims_boundaries_and_cancellation_discards_defaults() {
    use crate::hermes_cli::secret_prompt::{Keyboard, MaskedTerminal};
    for (keys, expected) in [
        ("\u{1f}value\u{1c}\n", "value"),
        ("\n", "fallback"),
        ("\x03", ""),
        ("", ""),
    ] {
        let mut terminal = MaskedTerminal {
            keyboard: Keyboard::Posix,
            keys: keys.chars().map(Ok),
            output: Vec::new(),
        };
        assert_eq!(
            prompt(&mut terminal, "Input", Some("fallback"), true).unwrap(),
            expected
        );
        let visible = String::from_utf8(terminal.output).unwrap();
        assert!(!visible.contains("fallback") && !visible.contains("value"));
    }
}
