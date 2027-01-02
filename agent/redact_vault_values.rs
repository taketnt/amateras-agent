//! Bound the number of remembered values per profile. Explicitly clear on logout.
use std::collections::VecDeque;
#[derive(Default)]
pub struct Vault(VecDeque<String>);
impl Vault {
    pub fn register(&mut self, s: &str) -> bool {
        if s.trim().is_empty() || s.len() > 131072 {
            return false;
        }
        self.0.retain(|old| old != s);
        self.0.push_front(s.into());
        self.0.truncate(64);
        true
    }
    pub fn clear(&mut self) {
        self.0.clear()
    }
    pub fn values(&self) -> Vec<String> {
        let mut values: Vec<_> = self.0.iter().cloned().collect();
        values.sort_by_key(|s| std::cmp::Reverse(s.len()));
        values
    }
}

pub const VAULT_REDACTION_MAX_PER_PROFILE: usize = 64;

pub const REDACTED_VAULT_VALUE: &str = "«redacted-vault-secret»";

/// profile home → values in registration order (oldest first)
static VAULT_REDACTION_VALUES: std::sync::Mutex<Vec<(String, Vec<String>)>> =
    std::sync::Mutex::new(Vec::new());

fn values_lock() -> std::sync::MutexGuard<'static, Vec<(String, Vec<String>)>> {
    VAULT_REDACTION_VALUES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The active profile home. An unresolvable home is one scope of its own, as a path never is.
pub fn vault_scope() -> String {
    crate::amateras_constants::get_amateras_home()
        .map(|home| home.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Register an exact vault secret value for model-facing redaction, and the form a text input
/// normalizes it to (CR/LF stripped), since that is what the page holds.
pub fn register_vault_redaction_value(value: &str) {
    if value.is_empty() {
        return;
    }
    let normalized = value.replace(['\r', '\n'], "");
    let scope = vault_scope();
    let mut all = values_lock();
    let index = match all.iter().position(|(s, _)| *s == scope) {
        Some(i) => i,
        None => {
            all.push((scope, Vec::new()));
            all.len() - 1
        }
    };
    let bucket = &mut all[index].1;
    for v in [value, normalized.as_str()] {
        if !v.is_empty() {
            bucket.retain(|old| old != v); // re-registering refreshes recency
            bucket.push(v.to_owned());
        }
    }
    let excess = bucket.len().saturating_sub(VAULT_REDACTION_MAX_PER_PROFILE);
    bucket.drain(..excess);
}

/// Drop the current profile's registered values (profile teardown / explicit lock).
pub fn clear_vault_redaction_values() {
    let scope = vault_scope();
    values_lock().retain(|(s, _)| *s != scope);
}

/// The vault values registered for the profile home `scope`, longest first (a substring never
/// shadows its superstring); equal lengths keep registration order, as Python's stable sort does.
pub fn vault_values(scope: &str) -> Vec<String> {
    let all = values_lock();
    let Some((_, bucket)) = all.iter().find(|(s, _)| s == scope) else {
        return Vec::new();
    };
    let mut values = bucket.clone();
    values.sort_by_key(|v| std::cmp::Reverse(v.chars().count()));
    values
}

/// Exact-substring scrub of every vault secret value registered for the current profile.
pub fn redact_registered_vault_values(text: &str) -> String {
    if values_lock().is_empty() || text.is_empty() {
        return text.to_owned();
    }
    let mut text = text.to_owned();
    for value in vault_values(&vault_scope()) {
        if text.contains(&value) {
            text = text.replace(&value, REDACTED_VAULT_VALUE);
        }
    }
    text
}

#[cfg(test)]
mod upstream_vault_tests {
    use super::*;

    #[test]
    fn registered_values_are_scrubbed_longest_first_and_bounded() {
        let scope = vault_scope();
        clear_vault_redaction_values();
        register_vault_redaction_value("pw-line\r\nnext");
        register_vault_redaction_value("pw");
        assert_eq!(
            vault_values(&scope),
            ["pw-line\r\nnext", "pw-linenext", "pw"]
        );
        assert_eq!(
            redact_registered_vault_values("a pw-linenext b pw"),
            format!("a {REDACTED_VAULT_VALUE} b {REDACTED_VAULT_VALUE}")
        );
        for i in 0..70 {
            register_vault_redaction_value(&format!("v{i:03}"));
        }
        let values = vault_values(&scope);
        assert_eq!(values.len(), VAULT_REDACTION_MAX_PER_PROFILE);
        assert!(!values.contains(&"pw".to_owned()) && values.contains(&"v069".to_owned()));
        clear_vault_redaction_values();
        assert!(vault_values(&scope).is_empty());
        assert_eq!(redact_registered_vault_values("v069"), "v069");
    }
}
