//! Styled panel fragments. Terminal cell measurement is shared with transcript browsing.
use super::cli_backtrack_browse::Cells;

pub type Fragments = Vec<(String, String)>;

pub struct Panel<'a> {
    lines: Fragments,
    border: String,
    width: usize,
    cells: &'a dyn Cells,
}

impl<'a> Panel<'a> {
    pub fn new(border: &str, width: usize, title: &str, style: &str, cells: &'a dyn Cells) -> Self {
        let mut lines = Vec::new();
        if title.is_empty() {
            lines.push((border.into(), format!("╭{}╮\n", "─".repeat(width))));
        } else {
            lines.push((border.into(), "╭─ ".into()));
            lines.push((style.into(), title.into()));
            let pad = width.saturating_sub(3).saturating_sub(cells.width(title));
            lines.push((border.into(), format!(" {}╮\n", "─".repeat(pad))));
        }
        Self {
            lines,
            border: border.into(),
            width,
            cells,
        }
    }

    pub fn row(&mut self, style: &str, text: &str) {
        let pad = self
            .width
            .saturating_sub(2)
            .saturating_sub(self.cells.width(text));
        self.lines.push((self.border.clone(), "│ ".into()));
        self.lines
            .push((style.into(), format!("{text}{}", " ".repeat(pad))));
        self.lines.push((self.border.clone(), " │\n".into()));
    }

    pub fn blank(&mut self) {
        self.lines.push((
            self.border.clone(),
            format!("│{}│\n", " ".repeat(self.width)),
        ));
    }

    pub fn close(mut self) -> Fragments {
        self.lines
            .push((self.border, format!("╰{}╯\n", "─".repeat(self.width))));
        self.lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Wide;
    impl Cells for Wide {
        fn width(&self, text: &str) -> usize {
            text.chars().count() * 2
        }
        fn wrap(&self, _: &str, _: usize, _: bool) -> Vec<String> {
            unreachable!()
        }
        fn clip(&self, _: &str, _: usize) -> String {
            unreachable!()
        }
    }

    #[test]
    fn wide_rows_use_cells() {
        let mut panel = Panel::new("", 8, "", "", &Wide);
        panel.row("", "東京");
        assert_eq!(panel.close()[2].1, "東京  ");
    }
}
