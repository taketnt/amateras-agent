//! Compare names with the frozen index and the latest delivered user note.
//! Each note describes the entire change since the frozen prompt.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const PREFIX: &str =
    "[System: The skills available in this conversation changed after its system prompt was built.";
const ADDED:&str="Now available (load with skill_view(name) when relevant, like the skills listed in the system prompt):";
const REMOVED: &str = "No longer available:";
pub const EMPTY_INDEX: &str = "No skills were listed when this session started.";

type Entries = BTreeMap<String, String>;
fn row_name(row: &str) -> &str {
    let raw = row.trim().strip_prefix("- ").unwrap_or("");
    raw.split_once(": ").map_or(raw, |p| p.0).trim()
}
fn csv(names: &str) -> impl Iterator<Item = &str> {
    names.split(',').map(str::trim).filter(|s| !s.is_empty())
}
pub fn index_entries(prompt: &str) -> Entries {
    let mut entries = Entries::new();
    let Some((_, rest)) = prompt.split_once("<available_skills>") else {
        return entries;
    };
    let Some((body, _)) = rest.split_once("</available_skills>") else {
        return entries;
    };
    for line in body.lines() {
        let name = row_name(line);
        if !name.is_empty() {
            entries
                .entry(name.into())
                .or_insert_with(|| line.trim_end().into());
        } else if let Some((_, tail)) = line.split_once("[names only]:") {
            for name in csv(tail) {
                entries.entry(name.into()).or_default();
            }
        }
    }
    entries
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Change {
    added: BTreeSet<String>,
    removed: BTreeSet<String>,
}
impl Change {
    fn parse(text: &str) -> Option<Self> {
        let tail = text.rsplit_once(PREFIX)?.1;
        let mut result = Self::default();
        let mut rows = tail.lines().skip(1).peekable();
        if rows.peek() == Some(&ADDED) {
            rows.next();
            while let Some(row) = rows.next_if(|s| s.starts_with("    - ")) {
                let name = row_name(row.trim_end_matches(']'));
                if !name.is_empty() {
                    result.added.insert(name.into());
                }
            }
        }
        if let Some(tail) = rows.find_map(|s| s.strip_prefix(REMOVED)) {
            result
                .removed
                .extend(csv(tail.trim_end_matches(']')).map(str::to_owned))
        }
        Some(result)
    }
    fn latest(history: &[Value]) -> Self {
        history
            .iter()
            .rev()
            .filter(|m| m["role"] == "user")
            .find_map(|m| {
                let content = &m["content"];
                if let Some(parts) = content.as_array() {
                    for part in parts.iter().rev() {
                        if let Some(change) = part["text"].as_str().and_then(Self::parse) {
                            return Some(change);
                        }
                    }
                }
                content
                    .as_str()
                    .and_then(Self::parse)
                    .or_else(|| m["api_content"].as_str().and_then(Self::parse))
            })
            .unwrap_or_default()
    }
    fn render(&self, current: &Entries) -> String {
        let mut out = PREFIX.to_string();
        if self.added.is_empty() && self.removed.is_empty() {
            out.push_str(" The skills listed in the system prompt are accurate again; earlier skill-change notes are superseded.");
        }
        if !self.added.is_empty() {
            out.push('\n');
            out.push_str(ADDED);
            for name in &self.added {
                let row = current[name].trim();
                out.push_str("\n    - ");
                out.push_str(row.strip_prefix("- ").unwrap_or(name))
            }
        }
        if !self.removed.is_empty() {
            out.push_str(&format!(
                "\n{REMOVED} {}",
                self.removed.iter().cloned().collect::<Vec<_>>().join(", ")
            ))
        }
        out.push(']');
        out
    }
}

/// `None` means discovery failed or the transport cannot persist notes.
/// An empty, successfully built index is a meaningful removal.
pub fn stage_skills_index_note(
    prompt: &str,
    current: Option<&str>,
    history: &[Value],
    provider: &str,
    mode: &str,
) -> Option<String> {
    if provider == "moa" || mode == "codex_app_server" {
        return None;
    }
    let stored = index_entries(prompt);
    if stored.is_empty() && !prompt.contains(EMPTY_INDEX) {
        return None;
    }
    let current = index_entries(current?);
    let told = Change::latest(history);
    let known = stored
        .keys()
        .chain(&told.added)
        .filter(|k| !told.removed.contains(*k))
        .collect::<BTreeSet<_>>();
    if known.iter().copied().eq(current.keys()) {
        return None;
    }
    let delta = Change {
        added: current
            .keys()
            .filter(|k| !stored.contains_key(*k))
            .cloned()
            .collect(),
        removed: stored
            .keys()
            .filter(|k| !current.contains_key(*k))
            .cloned()
            .collect(),
    };
    Some(delta.render(&current))
}

crate::native::patterns::compiled!(
    BLOCK_PATTERN,
    r#"(?s)<available_skills>\n?(.*?)</available_skills>"#
);

crate::native::patterns::compiled!(NAMES_ONLY_PATTERN, r#"\[names only\]:\s*(.+)$"#);

crate::native::inputs::fields! {
    Msg {
        content,
        role,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Msg {
        api_content,
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_not_user ["role"] ne => "user",
    }
}
