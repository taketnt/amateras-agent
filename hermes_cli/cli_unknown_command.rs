//! Suggestions for unhandled slash commands. Nothing in this module dispatches input.
use super::commands::COMMAND_REGISTRY;
use std::collections::HashMap;

pub fn known_commands(skills: impl IntoIterator<Item = String>) -> Vec<String> {
    COMMAND_REGISTRY
        .iter()
        .flat_map(|cmd| std::iter::once(cmd.name).chain(cmd.aliases.iter().copied()))
        .map(|name| format!("/{name}"))
        .chain(skills)
        .collect()
}

fn matching_characters(candidate: &[char], token: &[char]) -> usize {
    let mut positions: HashMap<char, Vec<usize>> = HashMap::new();
    for (index, ch) in token.iter().enumerate() {
        positions.entry(*ch).or_default().push(index);
    }
    if token.len() >= 200 {
        positions.retain(|_, slots| slots.len() <= token.len() / 100 + 1);
    }

    // Recursively partition around the longest contiguous match. Equal
    // lengths favor the earliest candidate position, then the earliest token.
    let mut pending = vec![(0, candidate.len(), 0, token.len())];
    let mut total = 0;
    while let Some((lo, hi, left, right)) = pending.pop() {
        let (mut a, mut b, mut count) = (lo, left, 0);
        let mut previous: HashMap<usize, usize> = HashMap::new();
        for (i, ch) in candidate.iter().enumerate().take(hi).skip(lo) {
            let mut next = HashMap::new();
            if let Some(matches) = positions.get(ch) {
                for &j in matches {
                    if j >= right {
                        break;
                    }
                    if j < left {
                        continue;
                    }
                    let length = previous.get(&j).copied().unwrap_or(0) + 1;
                    next.insert(j + 1, length);
                    if length > count {
                        (a, b, count) = (i + 1 - length, j + 1 - length, length);
                    }
                }
            }
            previous = next;
        }
        while a > lo && b > left && candidate[a - 1] == token[b - 1] {
            a -= 1;
            b -= 1;
            count += 1;
        }
        while a + count < hi && b + count < right && candidate[a + count] == token[b + count] {
            count += 1;
        }
        if count == 0 {
            continue;
        }
        total += count;
        if a > lo && b > left {
            pending.push((lo, a, left, b));
        }
        if a + count < hi && b + count < right {
            pending.push((a + count, hi, b + count, right));
        }
    }
    total
}

pub fn close_match<'a>(base: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let token: Vec<_> = base.chars().collect();
    let mut best = None;
    for name in known {
        let candidate: Vec<_> = name.chars().collect();
        let total = candidate.len() + token.len();
        if 10 * candidate.len().min(token.len()) < 3 * total {
            continue;
        }
        let ratio = if total == 0 {
            1.0
        } else {
            2.0 * matching_characters(&candidate, &token) as f64 / total as f64
        };
        if ratio >= 0.6 && best.is_none_or(|winner| (ratio, name) > winner) {
            best = Some((ratio, name));
        }
    }
    best.map(|(_, name)| name)
}

pub fn unknown_command_lines<'a>(
    typed: &str,
    known: impl IntoIterator<Item = &'a str>,
    revoked_notice: impl FnOnce(&str) -> Option<String>,
) -> (String, String) {
    let base = super::input_sanitize::words(typed).next().unwrap_or(typed);
    let help = "Type /help for available commands.".to_owned();
    if let Some(notice) = revoked_notice(base).filter(|s| !s.is_empty()) {
        return (notice, help);
    }
    let mut lead = format!("Unknown command: {base}. Nothing was sent.");
    if let Some(suggestion) = close_match(base, known) {
        lead.push_str(&format!(" Did you mean {suggestion}?"));
    }
    (lead, help)
}

pub fn messaging_only_line(name: &str) -> String {
    format!("/{name} is available only in the messaging gateway.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_cutoff_tie_break_and_unicode() {
        assert_eq!(close_match("/modle", ["/model", "/help"]), Some("/model"));
        assert_eq!(close_match("abc", ["abc1234"]), Some("abc1234"));
        assert_eq!(close_match("abc", ["abc12345"]), None);
        assert_eq!(close_match("/ax", ["/ay", "/az"]), Some("/az"));
        assert_eq!(close_match("/日本", ["/日本語"]), Some("/日本語"));
        assert_eq!(close_match("", [""]), Some(""));
    }

    #[test]
    fn avoid_suggesting_alternatives_for_disabled_or_gateway_commands() {
        let (line, _) = unknown_command_lines(" /unset private", ["/reset"], |base| {
            assert_eq!(base, "/unset");
            Some("disabled".into())
        });
        assert_eq!(line, "disabled");
        let (line, _) = unknown_command_lines("/modle sensitive", ["/model"], |_| None);
        assert!(line.contains("/model"));
        assert!(!line.contains("sensitive"));
        assert!(messaging_only_line("pause").contains("/pause"));
    }
}

#[test]
fn command_diagnostics_do_not_echo_arguments_after_record_separator() {
    let (lead, _) = unknown_command_lines("/wrong\u{1f}argument", [], |_| None);
    assert!(!lead.contains("argument"));
}
