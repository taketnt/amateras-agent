//! Bounded, session-local filename search. No subprocess or file contents.
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_ENTRIES: usize = 20_000;
pub(super) fn excluded(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".hg"
            | ".svn"
            | ".next"
            | ".cache"
            | ".venv"
            | "venv"
            | "node_modules"
            | "__pycache__"
            | "dist"
            | "build"
            | "target"
            | ".mypy_cache"
            | ".pytest_cache"
            | ".ruff_cache"
    )
}
pub(super) fn fuzzy_basename_rank(name: &str, query: &str) -> Option<(u8, usize)> {
    let lower = name.to_lowercase();
    let len = name.chars().count();
    if lower == query {
        return Some((0, len));
    }
    if lower.starts_with(query) {
        return Some((1, len));
    }
    let mut prev_upper = false;
    let mut word = String::new();
    for ch in name.chars() {
        let separator = matches!(ch, '-' | '_' | '.');
        if separator || (ch.is_uppercase() && !prev_upper) {
            if word.starts_with(query) {
                return Some((2, len));
            }
            word.clear();
        }
        if !separator {
            word.extend(ch.to_lowercase())
        }
        prev_upper = ch.is_uppercase();
    }
    if word.starts_with(query) {
        return Some((2, len));
    }
    if lower.contains(query) {
        return Some((3, len));
    }
    let mut chars = lower.chars();
    query
        .chars()
        .all(|ch| chars.any(|c| c == ch))
        .then_some((4, len))
}

pub(super) struct Entry {
    pub rel: String,
    pub dir: bool,
}
impl Entry {
    pub fn name(&self) -> &str {
        self.rel.rsplit('/').next().unwrap_or_default()
    }
}
/// Walk only normal components. Never follow a link to a different tree.
fn checked_dir(root: &Path, dir: &str) -> Option<PathBuf> {
    let mut at = root.to_owned();
    for part in Path::new(dir).components() {
        match part {
            std::path::Component::CurDir => continue,
            std::path::Component::Normal(name) => at.push(name),
            _ => return None,
        }
        if !at.symlink_metadata().ok()?.is_dir() {
            return None;
        }
    }
    Some(at)
}
pub(super) fn entries(root: &Path, dir: &str, recursive: bool) -> Vec<Entry> {
    let mut pending = VecDeque::from([dir.to_owned()]);
    let mut budget = MAX_ENTRIES;
    let mut rows = vec![];
    while let Some(parent) = pending.pop_front() {
        let Some(iter) = checked_dir(root, &parent).and_then(|p| p.read_dir().ok()) else {
            continue;
        };
        let mut batch = Vec::new();
        for result in iter.take(budget) {
            budget -= 1;
            let Ok(entry) = result else { continue };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.chars().any(char::is_control) || (recursive && excluded(&name)) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_file() && !kind.is_dir() {
                continue;
            }
            let rel = if parent.is_empty() {
                name
            } else {
                format!("{parent}/{name}")
            };
            batch.push(Entry {
                rel,
                dir: kind.is_dir(),
            });
        }
        batch.sort_by(|a, b| a.rel.cmp(&b.rel));
        if recursive && parent.matches('/').count() < 32 {
            pending.extend(
                batch
                    .iter()
                    .filter(|e| e.dir && !e.name().starts_with('.'))
                    .map(|e| e.rel.clone()),
            );
        }
        rows.extend(batch);
        if budget == 0 {
            break;
        }
    }
    rows
}
/// A single workspace per discovery handler; never share an index across actors.
#[derive(Default)]
pub(super) struct FileIndex {
    snapshot: Option<(PathBuf, Instant, Vec<Entry>)>,
}
impl FileIndex {
    pub fn search(&mut self, root: &Path, part: &str) -> Vec<&Entry> {
        if self
            .snapshot
            .as_ref()
            .is_none_or(|(dir, at, _)| dir != root || at.elapsed() >= Duration::from_secs(2))
        {
            let items = entries(root, "", true);
            self.snapshot = Some((root.into(), Instant::now(), items));
        }
        let query = part.to_lowercase();
        let mut hits = Vec::new();
        for item in &self.snapshot.as_ref().unwrap().2 {
            let name = item.name();
            if name.starts_with('.') && !query.starts_with('.') {
                continue;
            }
            if let Some(rank) = fuzzy_basename_rank(name, &query) {
                hits.push(((rank, !item.dir, item.rel.chars().count(), &item.rel), item));
            }
        }
        hits.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        hits.into_iter().take(30).map(|(_, item)| item).collect()
    }
}
