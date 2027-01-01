//! Optional first-visit instructions for a host after it authorizes a tool.
//! Never execute the command or expand shell substitutions.
use super::prompt_builder::{
    allowed, fingerprint, read_project, safe_label, scan_context_content, truncate_content,
};
use crate::tools::builtin::files::guards::sensitive_path;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashSet},
    path::{Component, Path, PathBuf},
};

const NAMES: [&str; 6] = [
    "AGENTS.override.md",
    "AGENTS.md",
    "agents.md",
    "CLAUDE.md",
    "claude.md",
    ".cursorrules",
];
const MAX_HINT_CHARS: usize = 32_000;

fn first_hint(dir: &Path, budget: &mut u64) -> Option<(&'static str, String)> {
    for name in NAMES {
        if let Ok(text) = read_project(&dir.join(name), budget) {
            if !text.is_empty() {
                return Some((name, text));
            }
        }
    }
    None
}

fn shell_paths(command: &str) -> Vec<String> {
    let mut paths = vec![];
    let mut word = String::new();
    let mut quote = None;
    let mut chars = command.chars();
    let mut segment_start = true;
    let mut navigate = false;
    while let Some(c) = chars.next() {
        if c == '\\' && quote != Some('\'') {
            let Some(next) = chars.next() else {
                return vec![];
            };
            word.push(next);
        } else if quote == Some(c) {
            quote = None
        } else if quote.is_some() {
            word.push(c)
        } else if matches!(c, '\'' | '"') {
            quote = Some(c)
        } else if c == '#' && word.is_empty() {
            for ch in chars.by_ref() {
                if ch == '\n' {
                    break;
                }
            }
            segment_start = true;
            navigate = false;
        } else if c.is_whitespace() || ";|&()".contains(c) {
            if !word.is_empty() {
                if segment_start && matches!(word.as_str(), "cd" | "pushd") {
                    navigate = true;
                } else if !word.starts_with('-') {
                    if (navigate || word.contains(['.', '/']))
                        && !word.contains("://")
                        && !word.starts_with("git@")
                    {
                        paths.push(std::mem::take(&mut word));
                    }
                    navigate = false;
                }
                segment_start = false;
                word.clear()
            }
            if ";|&()\n".contains(c) {
                segment_start = true;
                navigate = false
            }
        } else {
            word.push(c)
        }
    }
    if quote.is_some() {
        return vec![];
    }
    if !word.is_empty()
        && !word.starts_with('-')
        && (navigate || word.contains(['.', '/']))
        && !word.contains("://")
        && !word.starts_with("git@")
    {
        paths.push(word)
    }
    paths
}

pub struct SubdirectoryHintTracker {
    root: Option<PathBuf>,
    home: Option<PathBuf>,
    enabled: bool,
    visited: HashSet<PathBuf>,
    seen: HashSet<[u8; 32]>,
}
impl SubdirectoryHintTracker {
    pub fn new(cwd: &Path, home: Option<&Path>, enabled: bool) -> Self {
        let enabled = enabled && allowed();
        let mut state = Self {
            root: None,
            home: if enabled {
                home.and_then(|p| p.canonicalize().ok())
            } else {
                None
            },
            enabled,
            visited: HashSet::new(),
            seen: HashSet::new(),
        };
        state.rebind_working_dir(cwd);
        state
    }
    pub fn rebind_working_dir(&mut self, cwd: &Path) -> bool {
        if !self.enabled || !allowed() || !cwd.is_absolute() {
            return false;
        }
        let Ok(root) = cwd.canonicalize() else {
            return false;
        };
        if !root.is_dir()
            || root.parent().is_none()
            || sensitive_path(&root)
            || ["/home", "/root", "/workspace"]
                .iter()
                .any(|s| root == Path::new(s))
            || self.home.as_ref().is_some_and(|h| h.starts_with(&root))
        {
            return false;
        }
        if self.root.as_ref() == Some(&root) {
            return true;
        }
        self.seen.clear();
        self.visited.clear();
        self.visited.insert(root.clone());
        let mut budget = 2 * 1024 * 1024;
        if let Some((_, text)) = first_hint(&root, &mut budget) {
            self.seen.insert(fingerprint(&text));
        }
        self.root = Some(root);
        true
    }
    fn add_directories(&self, root: &Path, raw: &str, dirs: &mut BTreeSet<PathBuf>) {
        if raw.trim().is_empty() || raw.len() > 4096 {
            return;
        }
        let path = Path::new(raw);
        let path = if let Ok(rest) = path.strip_prefix("~") {
            let Some(home) = &self.home else { return };
            home.join(rest)
        } else {
            root.join(path)
        };
        let Ok(relative) = path.strip_prefix(root) else {
            return;
        };
        let mut current = root.to_owned();
        for part in relative.components() {
            match part {
                Component::Normal(name) => {
                    current.push(name);
                    if sensitive_path(&current) || current.is_symlink() {
                        return;
                    }
                }
                Component::CurDir => continue,
                Component::ParentDir if current != root => {
                    current.pop();
                }
                _ => return,
            }
        }
        if current.is_file() || (!current.exists() && current.extension().is_some()) {
            current.pop();
        }
        for dir in current.ancestors().take(5) {
            if self.visited.contains(dir) || !dir.starts_with(root) {
                break;
            }
            // Test each candidate, not just the leaf. A live parent above
            // an archived subtree may still have applicable instructions.
            if dir.strip_prefix(root).is_ok_and(|relative| {
                relative.iter().any(|part| {
                    part.to_str()
                        .is_some_and(super::search_policy::prune_directory)
                })
            }) {
                continue;
            }
            if dir.is_dir() && dir.canonicalize().as_deref().ok() == Some(dir) {
                dirs.insert(dir.to_owned());
            }
        }
    }
    pub fn check_tool_call(&mut self, tool: &str, args: &Value) -> Option<String> {
        if !self.enabled || !allowed() {
            return None;
        }
        let root = self.root.as_deref()?;
        let mut directories = BTreeSet::new();
        for key in ["path", "file_path", "workdir"] {
            if let Some(raw) = args[key].as_str() {
                self.add_directories(root, raw, &mut directories)
            }
        }
        if tool == "terminal" {
            if let Some(command) = args["command"].as_str().filter(|s| s.len() <= 65536) {
                for raw in shell_paths(command).into_iter().take(64) {
                    self.add_directories(root, &raw, &mut directories)
                }
            }
        }
        let mut hints = String::new();
        let mut budget = 8 * 1024 * 1024;
        for dir in directories {
            if budget == 0 || self.visited.len() >= 4096 {
                break;
            }
            let rel = dir.strip_prefix(root).ok()?.to_str()?;
            if !safe_label(rel) || !self.visited.insert(dir.clone()) {
                continue;
            }
            if let Some((name, text)) = first_hint(&dir, &mut budget) {
                if !self.seen.insert(fingerprint(&text)) {
                    continue;
                }
                let path = format!("{rel}/{name}");
                let (text, _) = scan_context_content(&text, name, false);
                let body = truncate_content(text, name, MAX_HINT_CHARS, &path, None);
                hints.push_str(&format!(
                    "\n\n[Subdirectory context discovered: {path}]\n{body}"
                ));
            }
        }
        (!hints.is_empty()).then_some(hints)
    }
}

pub fn matches_shell_operators(value: &str) -> bool {
    matches!(
        value,
        "&&" | "||" | "|" | ";" | "&" | ";;" | "|&" | "(" | ")"
    )
}

crate::native::inputs::fields! {
    Args {
        command => "",
    }
}

pub const MAX_ANCESTOR_WALK: usize = 5;
