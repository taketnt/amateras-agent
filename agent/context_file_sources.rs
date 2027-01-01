//! A content-free view of the exact discovery pass used to build the prompt.
use super::model_metadata::estimate_tokens_rough;
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Loaded,
    Truncated,
    Shadowed,
    Blocked,
    Flagged,
    Empty,
    Unreadable,
    Skipped,
    Suppressed,
    Duplicate,
}
impl Status {
    pub fn loaded(self) -> bool {
        matches!(self, Self::Loaded | Self::Truncated | Self::Flagged)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Loaded => "loaded",
            Self::Truncated => "truncated",
            Self::Shadowed => "shadowed",
            Self::Blocked => "blocked",
            Self::Flagged => "flagged",
            Self::Empty => "empty",
            Self::Unreadable => "unreadable",
            Self::Skipped => "skipped",
            Self::Suppressed => "suppressed",
            Self::Duplicate => "duplicate",
        }
    }
    fn display(self) -> (&'static str, &'static str) {
        match self {
            Self::Loaded => ("✓", ""),
            Self::Truncated => ("◐", "truncated — over context_file_max_chars"),
            Self::Shadowed => ("○", "not loaded — higher-priority context type wins"),
            Self::Blocked => ("✗", "not loaded — blocked by the prompt-injection scan"),
            Self::Flagged => ("⚠", "loaded — review the file"),
            Self::Empty => ("○", "not loaded — empty file"),
            Self::Unreadable => ("✗", "not loaded — could not be read"),
            Self::Skipped => ("✗", "not loaded — file refused"),
            Self::Suppressed => ("○", "not loaded — installation directory"),
            Self::Duplicate => ("○", "not loaded — identical contents"),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub label: String,
    pub path: PathBuf,
    pub chars: usize,
    pub est_tokens: usize,
    pub status: Status,
}
impl Source {
    pub(super) fn new(label: String, path: PathBuf, raw: &str, status: Status) -> Self {
        Self {
            label,
            path,
            chars: raw.chars().count(),
            est_tokens: estimate_tokens_rough(raw),
            status,
        }
    }
    pub fn as_json(&self) -> Value {
        json!({"label":self.label,"path":self.path.to_string_lossy(),"chars":self.chars,"est_tokens":self.est_tokens,
        "status":self.status.name(),"loaded":self.status.loaded()})
    }
}

fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',')
        }
        out.push(c)
    }
    out
}

pub fn render_context_file_lines(sources: &[Source]) -> Vec<String> {
    let Some(width) = sources.iter().map(|s| s.label.chars().count()).max() else {
        return vec![];
    };
    let mut lines = vec!["Context files".into()];
    for s in sources {
        let (glyph, note) = s.status.display();
        let mut line = format!(
            "{glyph} {:width$} ~{:>9} tokens",
            s.label,
            grouped(s.est_tokens)
        );
        if !note.is_empty() {
            line.push_str(&format!("  ({note})"))
        }
        lines.push(line);
    }
    lines
}

pub fn list_context_file_sources(config: &super::prompt_builder::ContextConfig) -> Vec<Source> {
    super::prompt_builder::build_context_files_prompt(config).sources
}

crate::native::inputs::fields! {
    @module option_inputs;
    Src {
        est_tokens || 0,
        status || "",
    }
}
