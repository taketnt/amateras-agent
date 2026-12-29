//! Secondary detector input. Remove only literal quotes around command words and options.
use super::{
    ansi_c::expand_ansi_c_quotes,
    parser_budget::{parser_budget, scan_shell, Inconclusive, Kind, Scan},
    quoted_newlines::mask_quoted_newlines,
    shell_heredoc::heredoc_body_spans,
};
use std::collections::BTreeSet;

fn assignment(s: &str) -> bool {
    s.split_once('=').is_some_and(|(n, _)| {
        !n.is_empty()
            && n.bytes()
                .enumerate()
                .all(|(i, c)| c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()))
    })
}
fn reserved(s: &str) -> bool {
    matches!(
        s,
        "if" | "then"
            | "else"
            | "elif"
            | "fi"
            | "for"
            | "while"
            | "until"
            | "do"
            | "done"
            | "case"
            | "esac"
            | "in"
            | "function"
            | "select"
            | "time"
            | "coproc"
    )
}
#[derive(Default)]
struct Word {
    start: Option<usize>,
    redirect: bool,
    complex: bool,
    literal: String,
    quotes: Vec<usize>,
}
impl Word {
    fn flush(&mut self, starts: &BTreeSet<usize>, drop: &mut [bool]) {
        let Some(i) = self.start else { return };
        let command = starts.contains(&i) && !assignment(&self.literal) && !reserved(&self.literal);
        if !self.complex && !self.redirect && (self.literal.starts_with('-') || command) {
            for &pos in &self.quotes {
                drop[pos] = true;
            }
        }
        *self = Self::default();
    }
}
/// All callbacks operate on detection text and UTF-8 byte positions. None means no extra variant.
pub fn unquoted_word_variant(
    command: &str,
    command_words: impl FnOnce(&str) -> BTreeSet<usize>,
    normalize: impl FnOnce(&str) -> String,
    mark_starts: impl FnOnce(&str, &str) -> String,
) -> Scan<Option<String>> {
    if !command.contains(['\'', '"']) {
        return Ok(None);
    }
    let mut bytes = command.as_bytes().to_vec();
    for span in heredoc_body_spans(command)? {
        for c in &mut bytes[span] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    }
    let input = String::from_utf8(bytes).map_err(|_| Inconclusive::InvalidOffset)?;
    let text = mask_quoted_newlines(&expand_ansi_c_quotes(&input)?)?;
    let starts = command_words(&text);
    let mut omit = vec![false; text.len()];
    let mut stack = vec![Word::default()];
    let mut arithmetic = None;
    scan_shell(&text, 0, &mut parser_budget(&text), |e| {
        if let Some(level) = arithmetic {
            if e.kind == Kind::Close && e.depth == level {
                arithmetic = None;
            }
            return Ok(true);
        }
        let raw = &text[e.start..e.end];
        let word = stack.last_mut().ok_or(Inconclusive::Unterminated)?;
        if e.kind == Kind::Close {
            word.flush(&starts, &mut omit);
            stack.pop();
            return Ok(true);
        }
        if e.kind == Kind::Char && e.quote.is_none() && " \t\r\n;&|()<>".contains(raw) {
            word.flush(&starts, &mut omit);
            word.redirect |= matches!(raw, "<" | ">");
            return Ok(true);
        }
        if e.kind == Kind::Comment || (raw == "\\\n" && word.start.is_none()) {
            return Ok(true);
        }
        word.start.get_or_insert(e.start);
        match e.kind {
            Kind::Quote => word.quotes.push(e.start),
            Kind::Open => {
                word.complex = true;
                if text[e.start..].starts_with("$((") {
                    arithmetic = Some(e.depth + 1);
                } else {
                    stack.push(Word::default());
                }
            }
            Kind::Char => {
                if matches!(raw, "$" | "\x60")
                    || (e.quote.is_some()
                        && !raw
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"_./:@%+=,-".contains(&c)))
                {
                    word.complex = true;
                }
                word.literal.push_str(raw);
            }
            _ => word.complex = true,
        }
        Ok(true)
    })?;
    if stack.len() != 1 {
        return Err(Inconclusive::Unterminated);
    }
    stack[0].flush(&starts, &mut omit);
    if !omit.iter().any(|&d| d) {
        return Ok(None);
    }
    let cleaned: String = text
        .char_indices()
        .filter_map(|(i, c)| (!omit[i]).then_some(c))
        .collect();
    Ok(Some(normalize(&mark_starts(&cleaned, " \n"))))
}
