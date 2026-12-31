//! Preserve frequently mentioned identifiers as exact search anchors.
use std::{cmp::Reverse, collections::HashMap};

pub const LEAN_ANCHOR_HEADING: &str = "## Anchor Index (mechanically extracted, exact)";
pub const LEAN_ANCHOR_BUDGET_CHARS: usize = 7_000;
const GROUPS: [(&str, usize); 7] = [
    ("PRs/issues", 120),
    ("commits", 40),
    ("branches", 40),
    ("files", 80),
    ("errors", 40),
    ("handles", 40),
    ("urls", 30),
];
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn path_char(c: char) -> bool {
    word(c) || "./-".contains(c)
}
fn boundary(s: &[char], i: usize) -> bool {
    (i > 0 && word(s[i - 1])) != s.get(i).copied().is_some_and(word)
}
fn prefix(s: &[char], literal: &str) -> bool {
    s.iter().copied().take(literal.len()).eq(literal.chars())
}

fn file_end(s: &[char], start: usize, end: usize) -> Option<usize> {
    let mut slash = None;
    let mut best = None;
    for i in start + 1..end {
        if s[i] == '/' {
            slash = Some(i);
        }
        if s[i] == '.' && slash.is_some_and(|p| i > p + 1) {
            for ext in [
                "py", "ts", "tsx", "js", "rs", "md", "yaml", "yml", "json", "toml", "sh",
            ] {
                let j = i + 1 + ext.len();
                if j <= end && boundary(s, j) && prefix(&s[i + 1..], ext) {
                    best = Some(j);
                }
            }
        }
    }
    best
}

fn scan(s: &[char], group: usize, mut emit: impl FnMut(&[char])) {
    let mut i = 0;
    while i < s.len() {
        let mut end = i;
        match group {
            0 if s[i] == '#' => {
                let mut j = i + 1;
                while j < s.len() && j - i <= 6 && s[j].is_ascii_digit() {
                    j += 1;
                }
                if j - i >= 4 && boundary(s, j) {
                    end = j;
                }
            }
            1 if boundary(s, i) && word(s[i]) => {
                let mut j = i;
                while j < s.len() && (s[j].is_ascii_digit() || ('a'..='f').contains(&s[j])) {
                    j += 1;
                }
                if (9..=40).contains(&(j - i)) && boundary(s, j) {
                    end = j;
                }
            }
            2 if boundary(s, i) => {
                if let Some(kind) = [
                    "fix/",
                    "feat/",
                    "docs/",
                    "refactor/",
                    "chore/",
                    "salvage/",
                    "ent/",
                ]
                .into_iter()
                .find(|k| prefix(&s[i..], k))
                {
                    let start = i + kind.len();
                    let mut j = start;
                    while j < s.len() && j - start < 60 && s[j].is_ascii() && path_char(s[j]) {
                        j += 1;
                    }
                    if j - start >= 3 {
                        end = j;
                    }
                }
            }
            3 if path_char(s[i]) => {
                let mut stop = i;
                while stop < s.len() && path_char(s[stop]) {
                    stop += 1;
                }
                if let Some(start) = (i..stop).find(|&k| boundary(s, k)) {
                    if let Some(j) = file_end(s, start, stop) {
                        emit(&s[start..j]);
                    }
                }
                i = stop;
                continue;
            }
            4 if boundary(s, i) && s[i].is_ascii_uppercase() => {
                let mut j = i;
                while j < s.len() && s[j].is_ascii_alphabetic() {
                    j += 1;
                }
                let name: String = s[i..j].iter().collect();
                if boundary(s, j)
                    && ((name.len() > 5 && name.ends_with("Error"))
                        || matches!(
                            name.as_str(),
                            "Exception" | "ENOSPC" | "EACCES" | "SIGKILL" | "Traceback"
                        ))
                {
                    end = j;
                    while end < s.len() && end - j < 90 && s[end] != '\n' {
                        end += 1;
                    }
                }
            }
            5 if s[i] == '@' => {
                let mut j = i + 1;
                while j < s.len() && j - i <= 30 && (s[j].is_ascii_alphanumeric() || s[j] == '-') {
                    j += 1;
                    if j - i >= 4 && boundary(s, j) {
                        end = j;
                    }
                }
            }
            6 if s[i] == 'h' => {
                let size = if prefix(&s[i..], "https://") {
                    8
                } else if prefix(&s[i..], "http://") {
                    7
                } else {
                    0
                };
                if size > 0 {
                    let start = i + size;
                    let mut j = start;
                    while j < s.len()
                        && j - start < 110
                        && !s[j].is_whitespace()
                        && !")\"'".contains(s[j])
                    {
                        j += 1;
                    }
                    if j - start >= 10 {
                        end = j;
                    }
                }
            }
            _ => {}
        }
        if end > i {
            emit(&s[i..end]);
            i = end;
        } else {
            i += 1;
        }
    }
}

pub fn build_anchor_index(text: &str) -> String {
    let chars: Vec<_> = text.chars().collect();
    let mut sections = Vec::new();
    let mut used = 0;
    for (group, (label, cap)) in GROUPS.into_iter().enumerate() {
        let mut counts = HashMap::<String, (usize, usize)>::new();
        let mut pos = 0;
        scan(&chars, group, |part| {
            let raw: String = part.iter().collect();
            let value = raw.trim().trim_end_matches(['.', ',', ';', ':']);
            if value.eq_ignore_ascii_case("@teknium") || value.eq_ignore_ascii_case("@teknium1") {
                return;
            }
            let entry = counts.entry(value.to_owned()).or_default();
            entry.0 += 1;
            entry.1 = pos;
            pos += 1;
        });
        if counts.is_empty() {
            continue;
        }
        let mut items: Vec<_> = counts.into_iter().collect();
        items.sort_unstable_by_key(|(_, rank)| Reverse(*rank));
        let names = items
            .into_iter()
            .take(cap)
            .map(|(v, (n, _))| if n > 1 { format!("{v}(x{n})") } else { v })
            .collect::<Vec<_>>()
            .join(", ");
        let line = format!("{label}: {names}");
        used += line.chars().count();
        if used > LEAN_ANCHOR_BUDGET_CHARS {
            break;
        }
        sections.push(line);
    }
    if sections.is_empty() {
        return String::new();
    }
    format!("\n\n{LEAN_ANCHOR_HEADING}\n{}\n(Exact identifiers from the compacted region — use these verbatim, and as session_search query anchors to recover their full context.)",sections.join("\n"))
}

pub const ORDERED_BRANCH_KINDS: &[&str] =
    &["fix", "feat", "docs", "refactor", "chore", "salvage", "ent"];

crate::native::patterns::compiled!(
    FILE_PATTERN,
    r#"\A(?:\b[\w./-]+/[\w.-]+\.(?:py|ts|tsx|js|rs|md|yaml|yml|json|toml|sh)\b)"#
);

crate::native::patterns::compiled!(PATH_RUN_PATTERN, r#"\A(?:[\w./-]+)"#);

crate::native::patterns::compiled!(WORD_BOUNDARY_PATTERN, r#"\b"#);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranked_by_frequency_then_last_mention() {
        let s = build_anchor_index(
            "#123 #234 #123 #345 deadbeef0 feat/new-thing src/main.rs @Teknium @alice",
        );
        assert!(s.contains("PRs/issues: #123(x2), #345, #234"));
        assert!(s.contains("commits: deadbeef0"));
        assert!(s.contains("branches: feat/new-thing"));
        assert!(s.contains("files: src/main.rs"));
        assert!(s.contains("handles: @alice"));
        assert!(!s.contains("@Teknium"));
    }
    #[test]
    fn exact_paths_urls_and_error_lines() {
        let s = build_anchor_index("ValueError: bad.\n日本/記事.md https://example.org/doc).");
        assert!(s.contains("errors: ValueError: bad\n"));
        assert!(s.contains("files: 日本/記事.md"));
        assert!(s.contains("urls: https://example.org/doc\n"));
        assert!(build_anchor_index("hello #12 @ab eeeeeeee").is_empty());
    }

    #[test]
    fn frequency_caps_and_section_budget() {
        let numbers = (100..=250)
            .map(|n| format!("#{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        let result = build_anchor_index(&numbers);
        let issues = result
            .lines()
            .find(|line| line.starts_with("PRs/issues: "))
            .unwrap();
        assert_eq!(issues.matches('#').count(), 120);
        assert!(issues.starts_with("PRs/issues: #250, #249"));
        let path = format!("dir/{}.rs", "a".repeat(7_000));
        let bounded = build_anchor_index(&format!("#123 {path} @alice"));
        assert!(bounded.contains("PRs/issues: #123"));
        assert!(!bounded.contains("files:") && !bounded.contains("handles:"));
    }
}
