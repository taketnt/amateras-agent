//! Provider-reported credit limits for a single completion. No client or key management.

/// An account with a partial output allowance can finish a smaller answer.
/// Reject fractions and malformed separators instead of guessing a token cap.
pub fn affordable_max_tokens_from_error(message: &str) -> Option<u64> {
    let lower = message.to_ascii_lowercase();
    let tail = lower.split_once("can only afford")?.1;
    if !tail.starts_with(char::is_whitespace) {
        return None;
    }
    let tail = tail.trim_start();
    let n = tail
        .find(|c: char| !c.is_ascii_digit() && c != ',')
        .unwrap_or(tail.len());
    let digits = tail[..n].trim_end_matches(',');
    let suffix = &tail[n..];
    if suffix.starts_with(char::is_alphabetic)
        || suffix
            .strip_prefix('.')
            .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
    {
        return None;
    }
    let mut groups = digits.split(',');
    let first = groups.next()?;
    if first.is_empty()
        || (digits.contains(',') && first.len() > 3)
        || groups.any(|part| part.len() != 3)
    {
        return None;
    }
    let cap = digits
        .replace(',', "")
        .parse::<u64>()
        .ok()?
        .checked_sub(64)?;
    (cap >= 512).then_some(cap)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_OPENROUTER_CACHE", InputType::Text, None),
        Input::new("AMATERAS_OPENROUTER_CACHE_TTL", InputType::Text, None),
        Input::new("OPENAI_BASE_URL", InputType::Text, None),
    ]
};

#[cfg(test)]
mod provider_limit_tests {
    use super::*;
    #[test]
    fn preserves_minimum_and_reserve() {
        for (raw, want) in [
            ("576", 512),
            ("577", 513),
            ("1,024", 960),
            ("1024", 960),
            ("1,234,567", 1234503),
        ] {
            for suffix in ["", " tokens.", ", please retry", "."] {
                assert_eq!(
                    affordable_max_tokens_from_error(&format!("You CAN ONLY AFFORD {raw}{suffix}")),
                    Some(want),
                    "{raw}{suffix}"
                );
            }
        }
    }
    #[test]
    fn rejects_non_integral_unusable_or_unrelated_amounts() {
        for raw in [
            "",
            "one",
            "0",
            "64",
            "575",
            "-1024",
            "1,23",
            "1234,567",
            "1,234,56",
            "1024.2",
            "1024e3",
            "1024tokens",
            "18446744073709551616",
        ] {
            assert_eq!(
                affordable_max_tokens_from_error(&format!("can only afford {raw}")),
                None,
                "{raw}"
            );
        }
        for raw in [
            "can afford 1000",
            "can only afford1000",
            "requested 1024",
            "balance is 1500",
        ] {
            assert_eq!(affordable_max_tokens_from_error(raw), None);
        }
    }
}
