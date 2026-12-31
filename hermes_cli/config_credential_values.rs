//! Reject display masks before writing credentials. Errors never include submitted values.
use super::config_secret_refs::{is_env_reference, is_sensitive_key};
use serde_json::Value;

fn candidate(value: &str) -> &str {
    let mut s = value.trim().trim_matches(['"', '\'']);
    if let Some((scheme, tail)) = s.split_once(char::is_whitespace) {
        if matches!(
            scheme.to_ascii_lowercase().as_str(),
            "bearer" | "basic" | "token" | "digest"
        ) {
            s = tail.trim_start();
        }
    }
    if is_env_reference(s) {
        ""
    } else {
        s
    }
}

fn marker(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if matches!(lower.as_str(), "redacted" | "<redacted>" | "(redacted)")
        || lower.starts_with("[redacted")
        || lower.starts_with("«redacted")
    {
        return true;
    }
    if let Some(c @ ('*' | '#' | '=' | '_' | '-')) = lower.chars().next() {
        return lower.starts_with(&format!("{c}{c}"))
            && lower.ends_with(c)
            && lower.trim_matches(c).trim() == "redacted";
    }
    false
}

fn bare(s: &str, shapes: bool) -> bool {
    if marker(s) {
        return true;
    }
    if !shapes {
        return false;
    }
    if s.starts_with("***") && s.trim_start_matches('*').chars().count() <= 4 {
        return true;
    }
    s.split_once("...")
        .or_else(|| s.split_once('…'))
        .is_some_and(|(a, b)| a.chars().count() <= 8 && matches!(b.chars().count(), 0 | 4))
}

fn masked(value: &str, shapes: bool) -> bool {
    let s = candidate(value);
    if s.is_empty() {
        return false;
    }
    marker(s)
        || s.split_whitespace().all(|token| {
            bare(token, shapes)
                || token.split_once(':').is_some_and(|(a, b)| {
                    !a.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && bare(b, shapes)
                })
                || token.split_once(['-', '_']).is_some_and(|(a, b)| {
                    !a.is_empty()
                        && a.len() <= 8
                        && a.as_bytes()[0].is_ascii_alphabetic()
                        && a.bytes().all(|c| c.is_ascii_alphanumeric())
                        && bare(b, shapes)
                })
        })
}

pub fn is_redacted_credential_value(value: &str) -> bool {
    masked(value, true)
}

pub fn refuse_redacted_env_value(key: &str, value: &str, stored: &[&str]) -> Result<(), String> {
    if !is_sensitive_key(key) {
        return Ok(());
    }
    let lower = key.to_ascii_lowercase();
    let password = matches!(
        lower.rsplit(['.', '_', '-']).next(),
        Some("password" | "passwd" | "passphrase")
    );
    let text = candidate(value);
    let matches_old = password
        && stored.iter().any(|&old| {
            if old.is_empty() || old == value || is_env_reference(old) {
                return false;
            }
            text == "***"
                || (masked(value, true)
                    && ["...", "…", "***"].iter().any(|&sep| {
                        text.split_once(sep).is_some_and(|(a, b)| {
                            old.starts_with(a) && old.ends_with(b.trim_start_matches('*'))
                        })
                    }))
        });
    if masked(value, !password)
        || matches_old
        || (password && stored.is_empty() && masked(value, true))
    {
        return Err("refusing to save a redacted credential".into());
    }
    Ok(())
}

fn identity(row: &Value) -> Option<(&str, &Value)> {
    for key in ["name", "id", "key"] {
        if row[key].is_string() || row[key].is_i64() {
            return Some((key, &row[key]));
        }
    }
    None
}

pub fn refuse_redacted_config_credentials(new: &Value, old: &Value) -> Result<(), String> {
    match new {
        Value::Object(map) => {
            for (key, value) in map {
                let prev = &old[key];
                if value == prev {
                    continue;
                }
                if let Some(s) = value.as_str() {
                    let prior: Vec<_> = prev.as_str().into_iter().collect();
                    refuse_redacted_env_value(key, s, &prior)?;
                } else {
                    refuse_redacted_config_credentials(value, prev)?;
                }
            }
        }
        Value::Array(items) => {
            for (i, row) in items.iter().enumerate() {
                let prior = if let Some(id) = identity(row) {
                    old.as_array()
                        .into_iter()
                        .flatten()
                        .find(|r| identity(r) == Some(id))
                } else {
                    old.get(i)
                };
                refuse_redacted_config_credentials(row, prior.unwrap_or(&Value::Null))?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn normalize_env_value_for_write(key: &str, value: &str) -> Result<String, String> {
    let name = key.to_ascii_uppercase();
    let credential = ["_API_KEY", "_TOKEN", "_SECRET"]
        .iter()
        .any(|s| name.ends_with(*s));
    let clean: String = value
        .chars()
        .filter(|&c| {
            (c >= ' ' || (c == '\t' && !credential))
                && !matches!(c, '\x7f' | '\u{85}' | '\u{2028}' | '\u{2029}')
        })
        .collect();
    refuse_redacted_env_value(key, &clean, &[])?;
    let out = if credential {
        clean.chars().filter(char::is_ascii).collect()
    } else {
        clean
    };
    refuse_redacted_env_value(key, &out, &[])?;
    Ok(out)
}

pub fn matches_bare_masks(value: &str) -> bool {
    matches!(
        value,
        "[redacted]" | "<redacted>" | "(redacted)" | "redacted"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn reject_masks_before_overwrite() {
        for value in [
            "Bearer sk-****WXYZ",
            "abc…1234",
            "[REDACTED PRIVATE KEY]",
            "## redacted ##",
            "«redacted:sk-…»",
        ] {
            assert!(normalize_env_value_for_write("EXA_API_KEY", value).is_err());
        }
        assert_eq!(
            normalize_env_value_for_write("LABEL", "a\tb\n").unwrap(),
            "a\tb"
        );
        assert!(!is_redacted_credential_value("${REF}"));
    }
    #[test]
    fn list_identity_survives_reorder() {
        let old = json!([{"id":"x","token":"***"},{"id":"y","token":"value"}]);
        let mut new = json!([{"id":"y","token":"value"},{"id":"x","token":"***"}]);
        assert!(refuse_redacted_config_credentials(&new, &old).is_ok());
        new[0]["token"] = json!("***");
        assert!(refuse_redacted_config_credentials(&new, &old).is_err());
    }
}
