//! Private run diagnostics. Never emit the original input if redaction fails.
use super::jobs_error_text::{ErrorRedactor, REDACTION_FAILED};
use std::{error::Error, fmt::Write, fs, path::Path};

const WORKER_STDERR_TAIL_CHARS: usize = 1500;

fn redact(text: &str, redactor: ErrorRedactor) -> String {
    std::panic::catch_unwind(|| redactor(text))
        .ok()
        .flatten()
        .unwrap_or_else(|| REDACTION_FAILED.into())
}
pub fn format_run_error(error: &dyn Error, redactor: ErrorRedactor) -> String {
    let mut chain = error.to_string();
    let mut next = error.source();
    while let Some(cause) = next {
        write!(chain, "\nCaused by: {cause}").unwrap();
        next = cause.source();
    }
    format!("## Error\n\n```\n{}\n```\n", redact(&chain, redactor))
}

pub fn external_worker_stderr_tail(path: &Path, redactor: ErrorRedactor) -> String {
    let Ok(bytes) = fs::read(path) else {
        return String::new();
    };
    let decoded = String::from_utf8_lossy(&bytes);
    let text = decoded.strip_prefix('\u{feff}').unwrap_or(&decoded).trim();
    if text.is_empty() {
        return String::new();
    }
    let failed = std::cell::Cell::new(false);
    let tail = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::agent::redaction::cut::hidden_tail(text, WORKER_STDERR_TAIL_CHARS, &|s| {
            redactor(s).unwrap_or_else(|| {
                failed.set(true);
                String::new()
            })
        })
    }))
    .ok()
    .filter(|_| !failed.get())
    .unwrap_or_else(|| REDACTION_FAILED.into());
    let ellipsis = if text.chars().count() > WORKER_STDERR_TAIL_CHARS {
        "…"
    } else {
        ""
    };
    format!("; worker stderr: {ellipsis}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, RandomState};
    #[test]
    fn diagnostic_redaction_fails_closed() {
        let error = std::io::Error::other("secret");
        let text = format_run_error(&error, |_| None);
        assert!(!text.contains("secret"));
        assert!(text.contains(REDACTION_FAILED));
    }
    #[test]
    fn cut_never_exposes_a_secret_fragment() {
        let p = std::env::temp_dir().join(format!(
            "aa-stderr-{:x}",
            RandomState::new().hash_one("stderr")
        ));
        fs::write(
            &p,
            format!("\u{feff}prefix private-key{}", "雪".repeat(1495)),
        )
        .unwrap();
        let text = external_worker_stderr_tail(&p, |s| Some(s.replace("private-key", "*")));
        assert!(text.starts_with("; worker stderr: …"));
        assert!(!text.contains("key"));
        assert_eq!(
            external_worker_stderr_tail(&p, |_| None),
            format!("; worker stderr: …{REDACTION_FAILED}")
        );
        fs::write(&p, format!("{} {}", "x".repeat(1500), "private-key")).unwrap();
        assert_eq!(
            external_worker_stderr_tail(&p, |s| Some(s.replace("private-key", "*")))
                .chars()
                .filter(|c| *c == 'x')
                .count(),
            1488
        );
        fs::remove_file(p).unwrap();
    }
}
