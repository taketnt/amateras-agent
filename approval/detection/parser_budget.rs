//! Shared bounded scanner. All ranges are UTF-8 byte offsets. Errors are inconclusive, never approval.
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{LazyLock, Mutex},
};
pub const MAX_SCAN_UNITS: usize = 4_000_000;
pub const SCAN_UNITS_PER_CHAR: usize = 16;
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Inconclusive {
    Budget,
    Depth,
    Unterminated,
    Unsupported,
    InvalidOffset,
    Expansion,
}
pub type Scan<T> = Result<T, Inconclusive>;
pub struct Budget {
    remaining: usize,
}
pub fn parser_budget(command: &str) -> Budget {
    Budget {
        remaining: MAX_SCAN_UNITS.saturating_add(command.len().saturating_mul(SCAN_UNITS_PER_CHAR)),
    }
}
impl Budget {
    pub fn with_limit(remaining: usize) -> Self {
        Self { remaining }
    }
    pub fn charge(&mut self, units: usize) -> Scan<()> {
        if units > self.remaining {
            self.remaining = 0;
            return Err(Inconclusive::Budget);
        }
        self.remaining -= units;
        Ok(())
    }
}
type Records = VecDeque<([u8; 32], bool)>;
static SCANS: LazyLock<Mutex<Records>> = LazyLock::new(Mutex::default);
pub fn record_scan(command: &str, complete: bool) {
    let key: [u8; 32] = Sha256::digest(command.as_bytes()).into();
    let mut q = SCANS.lock().unwrap_or_else(|e| e.into_inner());
    q.retain(|(k, _)| *k != key);
    if q.len() >= 256 {
        q.pop_front();
    }
    q.push_back((key, complete));
}
pub fn recorded_scan(command: &str) -> Option<bool> {
    let key: [u8; 32] = Sha256::digest(command.as_bytes()).into();
    SCANS
        .lock()
        .ok()?
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| *v)
}
pub(crate) fn comment(s: &str, i: usize) -> bool {
    let mut it = s[..i].chars().rev();
    let Some(prev) = it.next() else { return true };
    (prev.is_whitespace() || ";&|()<>".contains(prev))
        && it.take_while(|&c| c == '\\').count() % 2 == 0
}
pub(crate) fn next(s: &str, i: usize) -> Scan<char> {
    s.get(i..)
        .ok_or(Inconclusive::InvalidOffset)?
        .chars()
        .next()
        .ok_or(Inconclusive::Unterminated)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Char,
    Quote,
    Escape,
    Comment,
    Open,
    Close,
    Ansi,
}
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub quote: Option<char>,
    pub depth: usize,
    pub kind: Kind,
}
/// The visitor may stop at a command separator or a heredoc header by returning false.
pub fn scan_shell(
    s: &str,
    start: usize,
    b: &mut Budget,
    mut visit: impl FnMut(Span) -> Scan<bool>,
) -> Scan<()> {
    if !s.is_char_boundary(start) {
        return Err(Inconclusive::InvalidOffset);
    }
    let mut frames = Vec::new();
    let (mut quote, mut close, mut parens) = (None, None, 0usize);
    let mut i = start;
    while i < s.len() {
        let c = next(s, i)?;
        let mut e = Span {
            start: i,
            end: i + c.len_utf8(),
            quote,
            depth: frames.len(),
            kind: Kind::Char,
        };
        if c == '\0' {
            return Err(Inconclusive::Unsupported);
        }
        if quote.is_none() && c == '#' && comment(s, i) {
            e.kind = Kind::Comment;
            e.end = s[i..].find('\n').map_or(s.len(), |n| i + n);
        } else if c == '\\' && quote != Some('\'') {
            e.kind = Kind::Escape;
            e.end += next(s, e.end)?.len_utf8();
        } else if quote.is_none() && s[i..].starts_with("$'") {
            e.kind = Kind::Ansi;
            e.end += 1;
            loop {
                let ch = next(s, e.end)?;
                e.end += ch.len_utf8();
                if ch == '\'' {
                    break;
                }
                if ch == '\\' {
                    e.end += next(s, e.end)?.len_utf8();
                }
            }
        } else if quote == Some(c) || (quote.is_none() && matches!(c, '\'' | '"')) {
            e.kind = Kind::Quote;
            quote = if quote.is_some() { None } else { Some(c) };
        } else if quote.is_none() && close == Some(c) && parens == 0 {
            e.kind = Kind::Close;
            (quote, close, parens) = frames.pop().ok_or(Inconclusive::Unterminated)?;
        } else if quote != Some('\'') && (s[i..].starts_with("$(") || c == '\x60') {
            if frames.len() >= 64 {
                return Err(Inconclusive::Depth);
            }
            e.kind = Kind::Open;
            frames.push((quote, close, parens));
            quote = None;
            parens = 0;
            close = Some(if c == '$' {
                e.end += 1;
                ')'
            } else {
                '\x60'
            });
        } else if quote.is_none() && close == Some(')') {
            if c == '(' {
                parens += 1;
            } else if c == ')' {
                parens = parens.saturating_sub(1);
            }
        }
        b.charge(e.end - i)?;
        i = e.end;
        if !visit(e)? {
            return Ok(());
        }
    }
    if quote.is_some() || !frames.is_empty() {
        return Err(Inconclusive::Unterminated);
    }
    Ok(())
}
pub fn substitution_depth(command: &str) -> Scan<usize> {
    let mut b = parser_budget(command);
    let mut text = command.as_bytes().to_vec();
    for doc in super::shell_heredoc::iter_heredoc_bodies(command)? {
        if doc.quoted {
            text[doc.body].fill(b' ');
        }
    }
    let s = String::from_utf8(text).map_err(|_| Inconclusive::InvalidOffset)?;
    let mut depth = 0;
    scan_shell(&s, 0, &mut b, |e| {
        if e.kind == Kind::Open {
            depth = depth.max(e.depth + 1);
        }
        Ok(true)
    })?;
    Ok(depth)
}

crate::native::failure::named! {
    ParserBudgetExceeded: ["Exception"],
}

pub const MAX_RECORDED_SCANS: usize = 256;
