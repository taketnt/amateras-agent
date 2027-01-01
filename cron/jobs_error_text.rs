//! Bound diagnostics only after scanning the entire error for secrets.
use serde_json::Value;
use std::sync::OnceLock;

pub const MAX_PERSISTED_ERROR_CHARS: usize = 2000;
pub const REDACTION_FAILED: &str = "[REDACTED - redaction failed]";
/// The application redactor must force scrubbing including URL credentials.
pub type ErrorRedactor = fn(&str) -> Option<String>;
static REDACTOR: OnceLock<ErrorRedactor> = OnceLock::new();

pub fn install_error_redactor(redactor: ErrorRedactor) -> Result<(), ErrorRedactor> {
    REDACTOR.set(redactor)
}

fn sanitize(text: &str, redactor: Option<ErrorRedactor>) -> String {
    if text.is_empty() {
        return String::new();
    }
    let Some(safe) =
        redactor.and_then(|scan| std::panic::catch_unwind(|| scan(text)).ok().flatten())
    else {
        return REDACTION_FAILED.into();
    };
    safe.chars().take(MAX_PERSISTED_ERROR_CHARS).collect()
}
pub fn sanitize_persisted_error(text: &str) -> String {
    sanitize(text, REDACTOR.get().copied())
}

pub fn scrub_retained_stamps(job: &mut Value) {
    for key in ["last_failure", "last_fire_error"] {
        if let Some(detail) = job.get_mut(key).and_then(|v| v.get_mut("detail")) {
            if super::jobs_normalize::truthy(detail) {
                *detail =
                    sanitize_persisted_error(&super::jobs_normalize::value_text(detail)).into();
            }
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        last_failure,
        last_fire_error,
    }
}

crate::native::inputs::required! {
    Retained {
        detail,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Retained {
        detail,
    }
}

crate::native::inputs::assign! {
    Retained {
        set_detail ["detail"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_persists_unscanned_text() {
        assert_eq!(sanitize("", None), "");
        assert_eq!(sanitize("secret", None), REDACTION_FAILED);
        assert_eq!(sanitize("secret", Some(|_| None)), REDACTION_FAILED);
        let long = "雪".repeat(2001) + "secret";
        assert_eq!(
            sanitize(&long, Some(|s| s.strip_suffix("secret").map(str::to_owned))),
            "雪".repeat(2000)
        );
    }
}
