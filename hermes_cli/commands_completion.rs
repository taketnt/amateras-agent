//! Slash-command completion from public in-memory metadata. No plugin discovery or file scans.
use super::commands::COMMAND_REGISTRY;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub text: String,
    pub replace_chars: usize,
    pub detail: String,
}

fn item(text: &str, word: &str, detail: &str) -> Completion {
    Completion {
        text: text.to_owned(),
        replace_chars: word.chars().count(),
        detail: detail.to_owned(),
    }
}

pub fn file_size_label(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes}B"),
        1024..=1048575 => format!("{:.0}K", bytes as f64 / 1024.0),
        1048576..=1073741823 => format!("{:.1}M", bytes as f64 / 1048576.0),
        _ => format!("{:.1}G", bytes as f64 / 1073741824.0),
    }
}

pub fn score_path(path: &str, query: &str) -> u8 {
    if query.is_empty() {
        return 1;
    }
    let file = path.rsplit('/').next().unwrap_or("").to_lowercase();
    let q = query.to_lowercase();
    if file == q {
        return 100;
    }
    if file.starts_with(&q) {
        return 80;
    }
    if file.contains(&q) {
        return 60;
    }
    if path.to_lowercase().contains(&q) {
        return 40;
    }
    let mut wanted = q.chars().peekable();
    let mut prev = '_';
    let mut hits = 0;
    for c in file.chars() {
        if wanted.peek() == Some(&c) {
            if "_-./".contains(prev) {
                hits += 1;
            }
            wanted.next();
        }
        prev = c;
    }
    if wanted.next().is_some() {
        0
    } else if hits * 2 >= q.chars().count() {
        35
    } else {
        25
    }
}

pub fn split_args(text: &str) -> (Vec<&str>, &str) {
    let mut parts: Vec<_> = text.split_whitespace().collect();
    let current = if text.ends_with(char::is_whitespace) {
        ""
    } else {
        parts.pop().unwrap_or("")
    };
    (parts, current)
}

pub fn normalize_skill_token(token: &str) -> String {
    format!(
        "/{}",
        token
            .trim_start_matches('/')
            .replace('_', "-")
            .to_lowercase()
    )
}

#[derive(Default)]
pub struct SlashCommandCompleter {
    pub blocked: BTreeSet<String>,
    /// Approved skill, bundle and plugin command labels only.
    pub skills: BTreeMap<String, String>,
    pub bundles: BTreeMap<String, String>,
    pub plugins: BTreeMap<String, String>,
    pub arguments: BTreeMap<String, Vec<String>>,
    pub tools: BTreeMap<String, bool>,
    pub mcp_servers: BTreeSet<String>,
    pub connected: BTreeSet<String>,
    /// Trusted local index, most recently modified files first. Directories end with a slash.
    pub files: Vec<(String, Option<u64>)>,
}

impl SlashCommandCompleter {
    fn allowed(&self, command: &str) -> bool {
        !self.blocked.contains(command) && !self.blocked.contains(command.trim_start_matches('/'))
    }

    fn stacked(&self, completed: &[&str], word: &str) -> Vec<Completion> {
        if completed.len() >= 5 || !word.starts_with('/') {
            return Vec::new();
        }
        let mut used = BTreeSet::new();
        for &token in completed {
            let slug = normalize_skill_token(token);
            if !token.starts_with('/')
                || !self.allowed(&slug)
                || !self.skills.keys().any(|k| normalize_skill_token(k) == slug)
                || !used.insert(slug)
            {
                return Vec::new();
            }
        }
        let prefix = normalize_skill_token(word);
        self.skills
            .iter()
            .filter_map(|(name, description)| {
                let key = normalize_skill_token(name);
                if !self.allowed(&key) || !key.starts_with(&prefix) || used.contains(&key) {
                    return None;
                }
                let token = if key == prefix {
                    format!("{key} ")
                } else {
                    key
                };
                Some(item(&token, word, description))
            })
            .collect()
    }

    fn context(&self, word: &str) -> Vec<Completion> {
        let mut rows = Vec::new();
        let context = word.starts_with('@');
        if !context && (!word.contains('/') || word.contains("://")) {
            return rows;
        }
        let lower = word.to_lowercase();
        if context {
            for (label, detail) in [
                ("@diff", "Git working tree diff"),
                ("@staged", "Git staged diff"),
                ("@file:", "Attach a file"),
                ("@folder:", "Attach a folder"),
                ("@git:", "Git log with diffs"),
                ("@url:", "Web reference"),
            ] {
                if label.starts_with(&lower) && label != lower {
                    rows.push(item(label, word, detail));
                }
            }
        }
        let kind = ["@file", "@folder"]
            .into_iter()
            .find(|k| word == *k || word.starts_with(&format!("{k}:")));
        let fuzzy = context && kind.is_none();
        let query = if let Some(k) = kind {
            word[k.len()..].trim_start_matches(':')
        } else {
            word.strip_prefix('@').unwrap_or(word)
        };
        let mut scored: Vec<_> = self
            .files
            .iter()
            .filter_map(|(path, size)| {
                if path.chars().any(char::is_control) {
                    return None;
                }
                let dir = path.ends_with('/');
                if kind.is_some_and(|k| (k == "@folder") != dir) {
                    return None;
                }
                let score = if fuzzy {
                    score_path(path, query)
                } else {
                    u8::from(path.starts_with(query))
                };
                (score > 0).then_some((score, path, size))
            })
            .collect();
        if !query.is_empty() {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        }
        for (_, path, size) in scored.into_iter().take(30) {
            let prefix = if !context {
                ""
            } else if path.ends_with('/') {
                "@folder:"
            } else {
                "@file:"
            };
            let detail = if path.ends_with('/') {
                "dir".to_string()
            } else {
                size.map(file_size_label).unwrap_or_default()
            };
            rows.push(item(&format!("{prefix}{path}"), word, &detail));
        }
        rows
    }

    pub fn get_completions(&self, text: &str) -> Vec<Completion> {
        let (done, word) = split_args(text);
        if !text.starts_with('/') {
            return self.context(word);
        }
        let mut result = Vec::new();
        let Some(base) = done.first() else {
            let prefix = word.to_lowercase();
            let mut seen = BTreeSet::new();
            let mut append = |name: &str, detail: &str| {
                let slash = format!("/{}", name.trim_start_matches('/'));
                if self.allowed(&slash) && slash.starts_with(&prefix) && seen.insert(slash.clone())
                {
                    let exact = slash == prefix
                        && !matches!(slash.as_str(), "/model" | "/skin" | "/personality");
                    result.push(item(
                        &if exact { format!("{slash} ") } else { slash },
                        word,
                        detail,
                    ));
                }
            };
            for cmd in COMMAND_REGISTRY {
                if self.allowed(cmd.name) {
                    append(cmd.name, cmd.description);
                    for alias in cmd.aliases {
                        append(alias, cmd.description);
                    }
                }
            }
            for (name, detail) in self.bundles.iter().chain(&self.skills).chain(&self.plugins) {
                append(name, detail);
            }
            return result;
        };
        let base = base.to_lowercase();
        if !self.allowed(&base) {
            return result;
        }
        if self
            .skills
            .keys()
            .any(|k| normalize_skill_token(k) == normalize_skill_token(&base))
        {
            return self.stacked(&done, word);
        }
        let mut choices = Vec::new();
        let mut exact_ok = false;
        if base == "/tools" {
            if done.len() == 1 {
                choices.extend(["list".to_string(), "disable".into(), "enable".into()]);
            } else if matches!(done[1], "enable" | "disable") {
                exact_ok = true;
                for (name, enabled) in &self.tools {
                    if *enabled == (done[1] == "disable") {
                        choices.push(name.clone());
                    }
                }
                choices.extend(self.mcp_servers.iter().map(|s| format!("{s}:")));
                choices.retain(|name| !done[2..].contains(&name.as_str()));
            }
        } else if done.len() == 1 {
            if base == "/handoff" {
                choices.extend(
                    self.connected
                        .iter()
                        .filter(|n| {
                            matches!(
                                n.as_str(),
                                "slack" | "a2a" | "line" | "google_chat" | "teams"
                            )
                        })
                        .cloned(),
                );
            } else if let Some(allowed) = self.arguments.get(&base) {
                choices.clone_from(allowed);
            }
        }
        let lower = word.to_lowercase();
        choices
            .into_iter()
            .filter(|s| s.starts_with(&lower) && (exact_ok || *s != lower))
            .map(|s| item(&s, word, ""))
            .collect()
    }

    pub fn get_suggestion(&self, text: &str, history: Option<&str>) -> Option<String> {
        let previous = || {
            history?
                .strip_prefix(text)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        if !text.starts_with('/') {
            return previous();
        }
        let (done, word) = split_args(text);
        if done.first().is_some_and(|base| !self.allowed(base)) {
            return None;
        }
        let mut matches = self.get_completions(text);
        if done.is_empty() {
            matches.sort_by_key(|row| row.text.chars().count());
        }
        for row in matches {
            let tail: String = row.text.chars().skip(word.chars().count()).collect();
            if !tail.trim().is_empty() {
                return Some(tail);
            }
        }
        if done.is_empty() {
            None
        } else {
            previous()
        }
    }
}

crate::hermes_cli::config::readers! {
    Config {
        mcp_servers,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        skills => [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        mcp_servers || {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_ranking_and_context() {
        assert_eq!(score_path("src/file_ops.rs", "fo"), 35);
        assert_eq!(score_path("src/file_ops.rs", "file_ops.rs"), 100);
        let mut c = SlashCommandCompleter::default();
        c.files.push(("src/file_ops.rs".into(), Some(1024)));
        assert_eq!(c.get_completions("see @fo").last().unwrap().detail, "1K");
        assert!(c.get_completions("https://example.org/path").is_empty());
    }

    #[test]
    fn stacked_skills_stop_at_instruction() {
        let mut c = SlashCommandCompleter::default();
        c.skills.insert("/skill-a".into(), String::new());
        c.skills.insert("/skill-b".into(), String::new());
        assert_eq!(c.get_completions("/skill_a /s")[0].text, "/skill-b");
        assert!(c.get_completions("/skill-a explain /s").is_empty());
    }

    #[test]
    fn suppress_disabled_and_already_selected() {
        let mut c = SlashCommandCompleter::default();
        c.tools.insert("one".into(), false);
        c.tools.insert("two".into(), true);
        assert_eq!(c.get_completions("/tools enable ")[0].text, "one");
        assert!(c.get_completions("/tools enable one ").is_empty());
        assert_eq!(c.get_suggestion("/he", None).as_deref(), Some("lp"));
    }
}
