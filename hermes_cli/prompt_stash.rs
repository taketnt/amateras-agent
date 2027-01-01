//! Session-scoped Ctrl+S draft stack.
use serde_json::{json, Value};
use std::time::Instant;

pub const PREVIEW_WIDTH: usize = 60;
pub const MAX_STASH_ITEMS: usize = 20;
pub const ACTION_NOOP: &str = "noop";
pub const ACTION_STASHED: &str = "stashed";
pub const ACTION_RESTORED: &str = "restored";
pub const ACTION_OPEN_PANEL: &str = "open_panel";
pub const ACTION_CLOSE_PANEL: &str = "close_panel";

pub fn build_preview(text: &str, width: usize) -> String {
    let flat = text
        .replace("\r\n", "\n")
        .replace(['\r', '\n'], " ⏎ ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if width > 1 && flat.chars().count() > width {
        format!("{}…", flat.chars().take(width - 1).collect::<String>())
    } else {
        flat
    }
}

pub type Draft = (String, Vec<Value>);

#[derive(Clone, Debug, PartialEq)]
pub struct StashEntry {
    pub text: String,
    pub images: Vec<Value>,
    pub stashed_at: f64,
    pub preview: String,
}

impl StashEntry {
    pub fn as_dict(&self) -> Value {
        json!({"text":self.text,"images":self.images,"stashed_at":self.stashed_at,"preview":self.preview})
    }
}

pub struct PromptStash {
    items: Vec<StashEntry>,
    max_items: usize,
    start: Instant,
    pub panel_open: bool,
    pub panel_cursor: usize,
}

impl Default for PromptStash {
    fn default() -> Self {
        Self::new(MAX_STASH_ITEMS)
    }
}

impl PromptStash {
    pub fn new(max_items: usize) -> Self {
        Self {
            items: Vec::new(),
            max_items: max_items.max(1),
            start: Instant::now(),
            panel_open: false,
            panel_cursor: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items(&self) -> &[StashEntry] {
        &self.items
    }

    pub fn panel_rows(&self) -> Vec<Value> {
        self.items.iter().map(StashEntry::as_dict).collect()
    }

    pub fn indicator(&self) -> String {
        match self.len() {
            0 => String::new(),
            n if self.panel_open => format!("📌 {n} ▲"),
            n => format!("📌 {n}"),
        }
    }

    pub fn placeholder_hint(&self) -> String {
        match self.len() {
            0 => String::new(),
            1 => format!("Ctrl+S to restore: {}", self.items[0].preview),
            n => format!("Ctrl+S to browse {n} stashed drafts"),
        }
    }

    pub fn stash(&mut self, text: &str, images: &[Value]) -> bool {
        self.stash_at(text, images, self.start.elapsed().as_secs_f64())
    }

    pub fn stash_at(&mut self, text: &str, images: &[Value], stashed_at: f64) -> bool {
        if text.trim().is_empty() && images.is_empty() {
            return false;
        }
        let preview = build_preview(text, PREVIEW_WIDTH);
        let entry = StashEntry {
            text: text.into(),
            images: images.to_vec(),
            stashed_at,
            preview: if preview.is_empty() {
                "(images only)".into()
            } else {
                preview
            },
        };
        self.items.insert(0, entry);
        self.items.truncate(self.max_items);
        self.close_panel();
        true
    }

    pub fn peek(&self, index: usize) -> Option<&StashEntry> {
        self.items.get(index)
    }

    pub fn pop(&mut self, index: usize) -> Option<Draft> {
        if index >= self.len() {
            return None;
        }
        let entry = self.items.remove(index);
        if self.is_empty() {
            self.close_panel();
        }
        self.move_cursor(0);
        Some((entry.text, entry.images))
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.close_panel();
    }

    pub fn open_panel(&mut self) -> bool {
        if self.is_empty() {
            return false;
        }
        self.panel_open = true;
        self.panel_cursor = 0;
        true
    }

    pub fn close_panel(&mut self) {
        self.panel_open = false;
        self.panel_cursor = 0;
    }

    pub fn move_cursor(&mut self, delta: isize) -> usize {
        self.panel_cursor = self
            .panel_cursor
            .saturating_add_signed(delta)
            .min(self.len().saturating_sub(1));
        self.panel_cursor
    }

    pub fn delete_at_cursor(&mut self) -> bool {
        let index = self.move_cursor(0);
        self.pop(index).is_some()
    }

    pub fn restore_at_cursor(&mut self) -> Option<Draft> {
        let index = self.move_cursor(0);
        let result = self.pop(index)?;
        self.close_panel();
        Some(result)
    }
}

pub fn resolve_ctrl_s(
    stash: &mut PromptStash,
    text: &str,
    images: &[Value],
) -> (&'static str, Option<Draft>) {
    if stash.panel_open {
        stash.close_panel();
        return (ACTION_CLOSE_PANEL, None);
    }
    if stash.stash(text, images) {
        return (ACTION_STASHED, None);
    }
    match stash.len() {
        0 => (ACTION_NOOP, None),
        1 => (ACTION_RESTORED, stash.pop(0)),
        _ => {
            stash.open_panel();
            (ACTION_OPEN_PANEL, None)
        }
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    StashEntry {
        text,
        images => [],
        stashed_at => 0.0,
        preview => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_cap_and_selection() {
        let mut s = PromptStash::new(2);
        for line in ["a", "b", "c"] {
            assert_eq!(resolve_ctrl_s(&mut s, line, &[]).0, ACTION_STASHED);
        }
        assert_eq!(resolve_ctrl_s(&mut s, "", &[]).0, ACTION_OPEN_PANEL);
        assert_eq!(s.move_cursor(99), 1);
        assert_eq!(s.restore_at_cursor().unwrap().0, "b");
        assert_eq!(resolve_ctrl_s(&mut s, "", &[]).1.unwrap().0, "c");
        assert!(s.is_empty());
    }

    #[test]
    fn preview_and_images() {
        assert_eq!(build_preview(" 日\r\n 本\t語", 5), "日 ⏎ …");
        let mut s = PromptStash::default();
        assert!(!s.stash(" ", &[]));
        assert!(s.stash_at("", &[json!("img")], 42.0));
        assert_eq!(s.panel_rows()[0]["preview"], "(images only)");
        assert_eq!(s.pop(0).unwrap().1, vec![json!("img")]);
    }
}
