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
    // Redact before taking the tail so a secret spanning the boundary cannot
    // escape detection after its prefix disappears.
    let safe = redact(text, redactor);
    let skip = safe
        .chars()
        .count()
        .saturating_sub(WORKER_STDERR_TAIL_CHARS);
    let ellipsis = if text.chars().count() > WORKER_STDERR_TAIL_CHARS || skip != 0 {
        "…"
    } else {
        ""
    };
    let tail = &safe[safe
        .char_indices()
        .nth(skip)
        .map_or(safe.len(), |(index, _)| index)..];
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
        fs::remove_file(p).unwrap();
    }
}
