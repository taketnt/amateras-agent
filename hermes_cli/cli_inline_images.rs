//! Inline scrollback rows. Raw image transfers are emitted once, never
//! stored in replay history. The terminal host resolves local files only.
use serde_json::Value;
use std::path::Path;

pub const MAX_COLS: usize = 64;
pub const MAX_ROWS: usize = 16;
pub const VSCODE_HINT_ODDS: f64 = 0.2;

pub type Pixel = [u8; 4];
pub type Cell = (Pixel, Pixel);
pub type ImageRow = (String, String);

pub enum InlineImage {
    Kitty {
        color: [u8; 3],
        cols: usize,
        placeholders: Vec<String>,
        png_base64: String,
    },
    Iterm {
        cols: usize,
        rows: usize,
        png_base64: String,
    },
    Blocks(Vec<Vec<Cell>>),
}

fn passthrough(sequence: String, tmux: bool) -> String {
    if tmux {
        format!("\x1bPtmux;{}\x1b\\", sequence.replace('\x1b', "\x1b\x1b"))
    } else {
        sequence
    }
}

fn png_size(data: &str) -> Option<usize> {
    let unpadded = data.trim_end_matches('=');
    let padding = data.len() - unpadded.len();
    if data.is_empty()
        || data.len() % 4 != 0
        || padding > 2
        || !unpadded
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
    {
        return None;
    }
    Some(data.len() / 4 * 3 - padding)
}

fn half_block(([r, g, b, alpha], [u, v, w, bottom]): Cell) -> String {
    match (alpha >= 32, bottom >= 32) {
        (false, false) => "\x1b[0m ".into(),
        (true, false) => format!("\x1b[0m\x1b[38;2;{r};{g};{b}m▀"),
        (false, true) => format!("\x1b[0m\x1b[38;2;{u};{v};{w}m▄"),
        (true, true) => format!("\x1b[38;2;{r};{g};{b}m\x1b[48;2;{u};{v};{w}m▀"),
    }
}

pub fn image_rows(image: &InlineImage, tmux: bool) -> Option<Vec<ImageRow>> {
    let valid =
        |cols: usize, rows: usize| (1..=MAX_COLS).contains(&cols) && (1..=MAX_ROWS).contains(&rows);
    match image {
        InlineImage::Kitty {
            color,
            cols,
            placeholders,
            png_base64,
        } => {
            let rows = placeholders.len();
            if !valid(*cols, rows)
                || placeholders.iter().any(|s| {
                    s.contains(char::is_control)
                        || s.chars().count() > *cols + 1
                        || s.matches('\u{10eeee}').count() != *cols
                })
            {
                return None;
            }
            png_size(png_base64)?;
            let [r, g, b] = *color;
            let id = u32::from_be_bytes([0, r, g, b]);
            let mut transmit = String::new();
            let mut chunks = png_base64.as_bytes().chunks(4096).peekable();
            while let Some(piece) = chunks.next() {
                if transmit.is_empty() {
                    transmit.push_str(&format!(
                        "\x1b_Ga=T,U=1,i={id},c={cols},r={rows},f=100,q=2,"
                    ));
                } else {
                    transmit.push_str("\x1b_G");
                }
                let more = u8::from(chunks.peek().is_some());
                let payload = std::str::from_utf8(piece).ok()?;
                transmit.push_str(&format!("m={more};{payload}\x1b\\"));
            }
            let color = format!("\x01\x1b[38;2;{r};{g};{b}m\x02");
            let mut lines: Vec<_> = placeholders
                .iter()
                .map(|row| (format!("  {color}{row}\x01\x1b[39m\x02"), String::new()))
                .collect();
            lines.first_mut()?.1 = passthrough(transmit, tmux);
            Some(lines)
        }
        InlineImage::Iterm {
            cols,
            rows,
            png_base64,
        } => {
            if !valid(*cols, *rows) {
                return None;
            }
            let size = png_size(png_base64)?;
            let raw = format!(
                "\x1b]1337;File=inline=1;size={size};preserveAspectRatio=1;width={cols};height={rows}:{png_base64}\x07"
            );
            let up = if *rows > 1 {
                format!("\x1b[{}A", *rows - 1)
            } else {
                String::new()
            };
            let mut lines = vec![(String::new(), String::new()); *rows];
            lines.last_mut()?.1 = format!("\x1b7{up}\x1b[2C{}\x1b8", passthrough(raw, tmux));
            Some(lines)
        }
        InlineImage::Blocks(cells) => {
            if cells.is_empty() || cells.iter().any(|row| !valid(row.len(), cells.len())) {
                return None;
            }
            Some(
                cells
                    .iter()
                    .map(|row| {
                        let body: String = row.iter().copied().map(half_block).collect();
                        (format!("  {body}\x1b[0m"), String::new())
                    })
                    .collect(),
            )
        }
    }
}

pub fn vscode_images_hint(
    configured: &Value,
    probe: impl FnOnce() -> Option<bool>,
    random: impl FnOnce() -> f64,
) -> bool {
    let auto = configured.is_null()
        || configured == true
        || configured
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("auto"));
    auto && probe() == Some(false) && random() < VSCODE_HINT_ODDS
}

pub trait TerminalHost {
    fn inline_enabled_on_tty(&self) -> bool;
    fn columns(&self) -> usize;
    fn tmux(&self) -> bool;
    fn render_authorized_local(
        &self,
        path: &Path,
        max_cols: usize,
        max_rows: usize,
    ) -> Option<InlineImage>;
    fn print_row(&mut self, history: &str, raw_once: &str);
}

pub fn print_inline_images<'a>(
    host: &mut impl TerminalHost,
    paths: impl IntoIterator<Item = &'a Path>,
) {
    if !host.inline_enabled_on_tty() {
        return;
    }
    let limit = MAX_COLS.min(host.columns().saturating_sub(3));
    if limit == 0 {
        return;
    }
    for path in paths {
        let Some(image) = host.render_authorized_local(path, limit, MAX_ROWS) else {
            continue;
        };
        let fits = match &image {
            InlineImage::Kitty { cols, .. } | InlineImage::Iterm { cols, .. } => *cols <= limit,
            InlineImage::Blocks(cells) => cells.iter().all(|row| row.len() <= limit),
        };
        if !fits {
            continue;
        }
        if let Some(rows) = image_rows(&image, host.tmux()) {
            for (history, raw) in rows {
                host.print_row(&history, &raw);
            }
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TMUX", InputType::Text, None)]
};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn transfers_never_enter_replay_history() {
        let kitty = InlineImage::Kitty {
            color: [1, 2, 3],
            cols: 1,
            placeholders: vec!["\u{10eeee}".into(); 2],
            png_base64: "YWJj".into(),
        };
        let rows = image_rows(&kitty, true).unwrap();
        assert!(rows[0].1.starts_with("\x1bPtmux;"));
        assert!(rows[1].1.is_empty());
        assert!(rows.iter().all(|r| !r.0.contains("YWJj")));
        let iterm = InlineImage::Iterm {
            cols: 1,
            rows: 2,
            png_base64: "YQ==".into(),
        };
        let rows = image_rows(&iterm, false).unwrap();
        assert!(rows[0].1.is_empty());
        assert!(rows[1].1.contains("size=1;"));
        assert!(rows[1].1.starts_with("\x1b7\x1b[1A\x1b[2C"));
    }

    #[test]
    fn transparency_threshold_and_auto_probe() {
        assert_eq!(half_block(([0; 4], [0; 4])), "\x1b[0m ");
        assert!(half_block(([0; 4], [1, 2, 3, 32])).ends_with('▄'));
        assert!(!vscode_images_hint(&json!("off"), || panic!(), || panic!()));
        assert!(vscode_images_hint(&Value::Null, || Some(false), || 0.19));
        assert!(!vscode_images_hint(&json!(true), || Some(false), || 0.2));
        assert!(png_size("abc\x1b").is_none());
    }
}
