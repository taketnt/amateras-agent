use crate::utils::text::whitespace;
use std::collections::BTreeSet;
pub const DEFAULT_WAKE: &str = "Amateras";
pub fn normalize_wake_names(names: &[&str]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out: Vec<_> = names
        .iter()
        .map(|s| {
            s.split(whitespace)
                .filter(|w| !w.is_empty())
                .take(2)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|v| !v.is_empty() && seen.insert(v.to_lowercase()))
        .collect();
    out.sort_by_key(|s| {
        (
            std::cmp::Reverse(s.split_whitespace().count()),
            std::cmp::Reverse(s.chars().count()),
            s.to_lowercase(),
        )
    });
    out
}
pub fn default_wake_names(extra: &[&str]) -> Vec<String> {
    let mut names = extra.to_vec();
    names.push(DEFAULT_WAKE);
    normalize_wake_names(&names)
}
pub fn wake_gate_active(policy: &str, human_count: usize) -> bool {
    match policy
        .trim_matches(whitespace)
        .to_ascii_lowercase()
        .as_str()
    {
        "false" | "never" | "off" | "0" | "no" => false,
        "true" | "always" | "on" | "1" | "yes" => true,
        _ => human_count >= 2,
    }
}
fn separator(c: char) -> bool {
    whitespace(c) || ",.:;!-".contains(c)
}
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn take_label<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    let mut chars = text.chars();
    for expected in label.chars() {
        if !chars.next()?.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
    }
    Some(chars.as_str())
}
pub fn apply_wake_gate<'a>(
    text: &'a str,
    policy: &str,
    count: usize,
    names: &[&str],
) -> (bool, &'a str) {
    let text = text.trim_matches(whitespace);
    if text.is_empty() {
        return (false, "");
    }
    if !wake_gate_active(policy, count) {
        return (true, text);
    }
    let mut labels = normalize_wake_names(names);
    if labels.is_empty() {
        labels.push(DEFAULT_WAKE.into());
    }
    let soft = text.split_once(whitespace).and_then(|(s, r)| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "hey" | "ok" | "okay" | "yo"
        )
        .then(|| r.trim_start_matches(whitespace))
    });
    for part in soft.into_iter().chain([text]) {
        for label in &labels {
            if let Some(rest) = take_label(part, label) {
                if label.chars().last().is_some_and(word) != rest.chars().next().is_some_and(word) {
                    return (true, rest.trim_start_matches(separator));
                }
            }
        }
    }
    let end = text.trim_end_matches(|c: char| whitespace(c) || ",.:;!?".contains(c));
    for label in &labels {
        let n = label.chars().count();
        let Some((start, _)) = end.char_indices().rev().nth(n - 1) else {
            continue;
        };
        if end[..start].chars().last().is_some_and(separator)
            && take_label(&end[start..], label) == Some("")
        {
            return (true, end[..start].trim_end_matches(separator));
        }
    }
    (false, text)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_boundaries() {
        assert_eq!(
            apply_wake_gate("Hey Ada Lee, ping", "auto", 2, &["Ada", "Ada Lee"]),
            (true, "ping")
        );
        assert_eq!(
            apply_wake_gate("ping, ADA!", "always", 1, &["Ada"]),
            (true, "ping")
        );
        assert!(!apply_wake_gate("Adam", "on", 1, &["Ada"]).0);
        assert_eq!(apply_wake_gate("hi", "auto", 1, &[]), (true, "hi"));
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn wake_separators() {
        assert_eq!(
            apply_wake_gate("hey\u{1d}Ada Lee, hi", "auto", 2, &["Ada\u{1f}Lee"]),
            (true, "hi")
        );
        assert_eq!(
            apply_wake_gate("hi, Ada!", "off\u{1e}", 2, &["Ada"]),
            (true, "hi, Ada!")
        );
    }
}
