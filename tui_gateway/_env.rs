//! Tolerant numeric environment settings: absent, empty or malformed values
//! fall back to the default instead of stopping a worker.

/// Removes the digit separators Python accepts (`1_000`); `None` if one is misplaced.
fn digits_only(raw: &str) -> Option<String> {
    let chars: Vec<char> = raw.trim().chars().collect();
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let mut out = String::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        if c != '_' {
            out.push(c);
        } else if i == 0 || !digit(i - 1) || !digit(i + 1) {
            return None;
        }
    }
    Some(out)
}

fn env_number<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|raw| digits_only(&raw))
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(default)
}

pub fn env_float(name: &str, default: f64) -> f64 {
    env_number(name, default)
}

pub fn env_int(name: &str, default: i64) -> i64 {
    env_number(name, default)
}

#[cfg(test)]
mod tests {
    use super::digits_only;

    #[test]
    fn separators_are_accepted_only_between_digits() {
        assert_eq!(digits_only(" 1_000 ").as_deref(), Some("1000"));
        for raw in ["_1", "1_", "1__0", "1_.5"] {
            assert_eq!(digits_only(raw), None, "{raw}");
        }
    }
}
