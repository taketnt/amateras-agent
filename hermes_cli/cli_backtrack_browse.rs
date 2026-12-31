//! Scrollable, read-only transcript projection. The terminal renderer supplies
//! its own cell measurements for wide characters and grapheme clusters.
use serde_json::Value;
use std::collections::VecDeque;

pub const PROMPT_STYLE: &str = "class:backtrack-prompt bold";
pub const SELECTED_STYLE: &str = "class:backtrack-prompt-selected reverse";
pub const REPLY_STYLE: &str = "class:backtrack-reply";
pub const BORDER: &str = "class:clarify-border";
pub type Turn = (String, String);
pub type Row = (&'static str, String);
pub type Span = (usize, usize);

/// The caller supplies the same user-turn ordinals as /undo and the visible
/// assistant projection, which excludes tool-only rows and hidden handoffs.
pub fn transcript_turns(
    history: &[Value],
    starts: &[usize],
    prompts: &[String],
    visible_text: impl Fn(&Value) -> Option<String>,
) -> Vec<Turn> {
    let mut turns = Vec::new();
    for (i, start) in starts.iter().copied().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(history.len());
        let Some(rows) = history.get(start.saturating_add(1)..end) else {
            return Vec::new();
        };
        let reply = rows
            .iter()
            .filter(|row| row["role"] == "assistant")
            .filter_map(&visible_text)
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        turns.push((prompts.get(i).cloned().unwrap_or_default(), reply));
    }
    turns
}

pub trait Cells {
    fn width(&self, text: &str) -> usize;
    fn wrap(&self, text: &str, width: usize, break_long_words: bool) -> Vec<String>;
    fn clip(&self, text: &str, width: usize) -> String;
}

struct Block {
    marker: char,
    text: String,
    width: usize,
    rows: Vec<String>,
}

/// Keep this cache local to a viewer and drop it on a session or terminal change.
#[derive(Default)]
pub struct Pager {
    blocks: VecDeque<Block>,
    pub scroll_offset: usize,
    pub reveal: bool,
    pub page: usize,
}

pub struct Panel {
    pub title: String,
    pub border: &'static str,
    pub width: usize,
    pub rows: Vec<Row>,
}

pub fn pager_geometry(
    (columns, lines): (usize, usize),
    reserved_below: usize,
    hint_rows: usize,
) -> (usize, usize) {
    let width = columns.saturating_sub(5).max(20);
    let body = lines
        .saturating_sub(reserved_below)
        .saturating_sub(2)
        .saturating_sub(hint_rows)
        .max(3);
    (width, body)
}

pub fn scroll_into_view(offset: usize, span: Span, visible: usize, total: usize) -> usize {
    let (first, end) = span;
    let next = if first < offset {
        first
    } else if end > offset.saturating_add(visible) {
        first.min(end - visible)
    } else {
        offset
    };
    next.min(total.saturating_sub(visible))
}

pub fn fit_browse_hint(hint: &str, width: usize, cells: &impl Cells) -> String {
    let parts = hint.split(" · ").collect::<Vec<_>>();
    let [label, scroll, prompts, edit, fork, back] = parts.as_slice() else {
        return hint.to_owned();
    };
    if cells.width(hint) <= width {
        return hint.to_owned();
    }
    let scroll = scroll.split(' ').next().unwrap_or_default();
    let prompts = prompts.split(' ').next().unwrap_or_default();
    let nav = format!("{scroll} {prompts}");
    for candidate in [
        format!("{label} · {nav} · {edit} · {fork} · {back}"),
        format!("{label} · {nav} · {edit} · {back}"),
        format!("{label} · {edit} · {back}"),
        format!("{label} · {back}"),
    ] {
        if cells.width(&candidate) <= width {
            return candidate;
        }
    }
    label.to_string()
}

pub struct View<'a> {
    pub selected_ordinal: usize,
    pub terminal_size: (usize, usize),
    pub reserved_below: usize,
    pub title: &'a str,
    pub hint: &'a str,
}

impl Pager {
    fn block(&mut self, marker: char, text: &str, width: usize, cells: &impl Cells) -> &[String] {
        let hit = self
            .blocks
            .iter()
            .position(|b| b.marker == marker && b.width == width && b.text == text);
        if let Some(block) = hit.and_then(|i| self.blocks.remove(i)) {
            self.blocks.push_back(block);
        } else {
            let mut rows = Vec::new();
            for line in text.lines() {
                if line.trim().is_empty() {
                    rows.push(String::new());
                } else {
                    rows.extend(cells.wrap(line, width.saturating_sub(2).max(1), true));
                }
            }
            if rows.is_empty() {
                rows.push(String::new());
            }
            for (i, row) in rows.iter_mut().enumerate() {
                let prefix = if i == 0 { marker } else { ' ' };
                *row = format!("{prefix} {row}");
            }
            if self.blocks.len() >= 1024 {
                self.blocks.pop_front();
            }
            self.blocks.push_back(Block {
                marker,
                text: text.into(),
                width,
                rows,
            });
        }
        &self.blocks.back().expect("block inserted").rows
    }

    pub fn transcript_rows(
        &mut self,
        turns: &[Turn],
        selected: usize,
        width: usize,
        cells: &impl Cells,
    ) -> (Vec<Row>, Span) {
        let mut rows = Vec::new();
        let mut span = (0, 0);
        for (i, (prompt, reply)) in turns.iter().enumerate() {
            let style = if selected == i {
                SELECTED_STYLE
            } else {
                PROMPT_STYLE
            };
            let first = rows.len();
            for row in self.block('›', prompt, width, cells) {
                rows.push((style, row.clone()));
            }
            if selected == i {
                span = (first, rows.len());
            }
            if !reply.is_empty() {
                rows.push((REPLY_STYLE, String::new()));
                for row in self.block('•', reply, width, cells) {
                    rows.push((REPLY_STYLE, row.clone()));
                }
            }
            if i + 1 < turns.len() {
                rows.push((REPLY_STYLE, String::new()));
            }
        }
        (rows, span)
    }

    pub fn render_pager(&mut self, turns: &[Turn], view: &View<'_>, cells: &impl Cells) -> Panel {
        let (width, _) = pager_geometry(view.terminal_size, view.reserved_below, 1);
        let hint = fit_browse_hint(view.hint, width, cells);
        let hints = cells.wrap(&hint, width, false);
        let (_, visible) = pager_geometry(view.terminal_size, view.reserved_below, hints.len());
        let (body, span) = self.transcript_rows(turns, view.selected_ordinal, width, cells);
        self.page = visible;
        self.scroll_offset = self.scroll_offset.min(body.len().saturating_sub(visible));
        if std::mem::take(&mut self.reveal) {
            self.scroll_offset = scroll_into_view(self.scroll_offset, span, visible, body.len());
        }
        let mut rows: Vec<_> = body
            .into_iter()
            .skip(self.scroll_offset)
            .take(visible)
            .collect();
        rows.extend(hints.into_iter().map(|row| ("class:clarify-hint", row)));
        Panel {
            title: cells.clip(view.title, width - 2),
            border: BORDER,
            width: width + 2,
            rows,
        }
    }
}

crate::native::inputs::fields! {
    Message {
        role,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Mono;
    impl Cells for Mono {
        fn width(&self, s: &str) -> usize {
            s.chars().count()
        }
        fn wrap(&self, s: &str, width: usize, _: bool) -> Vec<String> {
            s.chars()
                .collect::<Vec<_>>()
                .chunks(width)
                .map(|c| c.iter().collect())
                .collect()
        }
        fn clip(&self, s: &str, width: usize) -> String {
            s.chars().take(width).collect()
        }
    }

    #[test]
    fn span_wrapping_and_reveal() {
        let history = [
            json!({"role":"user"}),
            json!({"role":"assistant","content":" visible "}),
            json!({"role":"tool","content":"not shown"}),
            json!({"role":"user"}),
        ];
        let turns = transcript_turns(&history, &[0, 3], &["abcdef".into()], |m| {
            m["content"].as_str().map(str::to_string)
        });
        assert_eq!(turns[0].1, "visible");
        let mut pager = Pager::default();
        let (rows, span) = pager.transcript_rows(&turns, 0, 5, &Mono);
        assert_eq!(span, (0, 2));
        assert_eq!(rows[1], (SELECTED_STYLE, "  def".into()));
        assert_eq!(scroll_into_view(0, (3, 20), 4, 23), 3);
        assert_eq!(scroll_into_view(8, (3, 5), 4, 23), 3);
        assert_eq!(scroll_into_view(0, (3, 5), 4, 23), 1);
        assert_eq!(pager_geometry((10, 4), 8, 3), (20, 3));
    }

    #[test]
    fn progressively_shorten_hint() {
        let hint = "Browse · ↑ scroll · → prompt · edit · fork · back";
        assert_eq!(fit_browse_hint(hint, 13, &Mono), "Browse · back");
        assert_eq!(fit_browse_hint(hint, 9, &Mono), "Browse");
        assert_eq!(fit_browse_hint(hint, 80, &Mono), hint);
    }
}
