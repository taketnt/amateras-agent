//! Cut long text without leaving part of a secret at the cut.
//!
//! `clean_cut` proves a cut instead of knowing the patterns. Either the kept side and a little
//! beyond it read the same after hiding both sides together, so hiding found nothing at the cut.
//! Or hiding the two sides apart gives exactly what hiding them together gives, so no secret spans
//! the cut. Otherwise the cut moves into the kept side until one of them holds. Positions count
//! characters, as upstream's do.
use crate::utils::text::strip_ansi;

/// Text either side of a cut a caller keeps for the check.
pub const CONTEXT_CHARS: usize = 8_192;
/// What the check reads of it when no private key is near, and from there to the ends of the lines.
const NEAR_CHARS: usize = 1_024;
/// How much further back a line's start, or that of a private key, is looked for.
pub const LONG_RUN_CHARS: usize = 65_536;
/// Hiding must have found nothing up to this far beyond the cut.
const MARGIN_CHARS: usize = 32;
const PRIVATE_KEY_CUES: [&str; 2] = ["PRIVATE KEY", "Private-Lines:"];
/// Ends a saved terminal output at its limit.
pub const SPILL_CAP_NOTICE: &str = "\n... [spill capped at 5,000,000 chars] ...\n";
/// Ends a line that `read_file` cut at its length limit.
pub const CUT_LINE_MARK: &str = "... [truncated]";
const MAX_STEPS: usize = 24;

pub type Hide<'a> = dyn Fn(&str) -> String + 'a;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keep {
    Head,
    Tail,
}

/// `_BREAK_RE`: `[\s,;&{}()\[\]<>|]`.
fn break_char(c: char) -> bool {
    crate::utils::text::whitespace(c) || ",;&{}()[]<>|".contains(c)
}

fn sub(chars: &[char], start: usize, end: usize) -> String {
    let end = end.min(chars.len());
    chars[start.min(end)..end].iter().collect()
}

fn find_in(chars: &[char], needle: &str, lo: usize, hi: usize) -> Option<usize> {
    let needle: Vec<char> = needle.chars().collect();
    let hi = hi.min(chars.len());
    (lo..=hi.saturating_sub(needle.len()))
        .take_while(|_| lo + needle.len() <= hi)
        .find(|&i| chars[i..i + needle.len()] == needle[..])
}

fn rfind_in(chars: &[char], needle: &str, lo: usize, hi: usize) -> Option<usize> {
    let needle: Vec<char> = needle.chars().collect();
    let hi = hi.min(chars.len());
    if lo + needle.len() > hi {
        return None;
    }
    (lo..=hi - needle.len())
        .rev()
        .find(|&i| chars[i..i + needle.len()] == needle[..])
}

/// Where to cut `text` instead of at `at` so no secret spans the cut. `keep` is the side that is
/// shown: `Head` moves the cut back, `Tail` moves it forward. `hide` is what the shown text goes
/// through later.
pub fn clean_cut(text: &str, at: usize, hide: &Hide<'_>, keep: Keep) -> usize {
    let chars: Vec<char> = text.chars().collect();
    clean_cut_chars(&chars, at, hide, keep)
}

fn clean_cut_chars(chars: &[char], at: usize, hide: &Hide<'_>, keep: Keep) -> usize {
    if !(0 < at && at < chars.len()) {
        return at;
    }
    let (start, end) = window(chars, at);
    let window = strip_ansi(&sub(chars, start, end)).into_owned();
    let hidden = hide(&window);
    if hidden == window
        || match keep {
            Keep::Head => {
                hidden.starts_with(&*strip_ansi(&sub(chars, start, end.min(at + MARGIN_CHARS))))
            }
            Keep::Tail => hidden.ends_with(&*strip_ansi(&sub(
                chars,
                start.max(at.saturating_sub(MARGIN_CHARS)),
                end,
            ))),
        }
    {
        return at;
    }
    for cut in candidates(chars, at, start, end, keep) {
        let left = hide(&strip_ansi(&sub(chars, start, cut)));
        let right = hide(&strip_ansi(&sub(chars, cut, end)));
        if format!("{left}{right}") == hidden {
            return cut;
        }
    }
    match keep {
        Keep::Head => start,
        Keep::Tail => end,
    }
}

/// The first `limit` characters of `text` with its secrets hidden, less when a secret crosses that end.
pub fn hidden_head(text: &str, limit: usize, hide: &Hide<'_>) -> String {
    let chars: Vec<char> = text.chars().collect();
    hide(&sub(
        &chars,
        0,
        clean_cut_chars(&chars, limit, hide, Keep::Head),
    ))
}

/// The last `limit` characters of `text` with its secrets hidden, less when a secret crosses that start.
pub fn hidden_tail(text: &str, limit: usize, hide: &Hide<'_>) -> String {
    let chars: Vec<char> = text.chars().collect();
    let at = chars.len().saturating_sub(limit);
    hide(&sub(
        &chars,
        clean_cut_chars(&chars, at, hide, Keep::Tail),
        chars.len(),
    ))
}

/// Whether `hide` changes anything in the text around `at`.
pub fn hidden_near(text: &str, at: usize, hide: &Hide<'_>) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let (start, end) = window(&chars, at);
    let window = strip_ansi(&sub(&chars, start, end)).into_owned();
    hide(&window) != window
}

/// Head, notice and tail of a cut text. With a `secret` near a cut each side is hidden by itself
/// first: what stands in one side can keep the rules from seeing a secret in the other.
pub fn join_cut(head: &str, notice: &str, tail: &str, secret: bool, hide: &Hide<'_>) -> String {
    if secret {
        let head = hide(&strip_ansi(head));
        let tail = hide(&strip_ansi(tail));
        return format!("{head}{notice}{tail}");
    }
    format!("{head}{notice}{tail}")
}

/// `shown`, cut out of `before + shown + after`, without the ends that are part of a secret.
pub fn seal(before: &str, shown: &str, after: &str, hide: &Hide<'_>) -> String {
    let before: Vec<char> = before.chars().collect();
    let before = &before[before.len().saturating_sub(CONTEXT_CHARS + LONG_RUN_CHARS)..];
    let after: Vec<char> = after.chars().take(CONTEXT_CHARS).collect();
    let shown: Vec<char> = shown.chars().collect();
    let text: Vec<char> = [before, &shown[..], &after[..]].concat();
    let end = if after.is_empty() {
        text.len()
    } else {
        clean_cut_chars(&text, before.len() + shown.len(), hide, Keep::Head)
    };
    let start = if before.is_empty() {
        0
    } else {
        clean_cut_chars(&text, before.len(), hide, Keep::Tail)
    };
    sub(&text, start.max(before.len()), end)
}

/// What to read around a cut: whole lines, and the private key block the cut is in.
fn window(text: &[char], at: usize) -> (usize, usize) {
    let floor = at.saturating_sub(CONTEXT_CHARS + LONG_RUN_CHARS);
    let far = sub(text, at.saturating_sub(CONTEXT_CHARS), at + CONTEXT_CHARS);
    let context = if PRIVATE_KEY_CUES.iter().any(|cue| far.contains(cue)) {
        CONTEXT_CHARS
    } else {
        NEAR_CHARS
    };
    let mut start = at.saturating_sub(context);
    if let Some(cue) = rfind_in(text, PRIVATE_KEY_CUES[0], floor, start) {
        if sub(text, floor.max(cue.saturating_sub(32)), cue).contains("BEGIN") {
            start = cue; // an unfinished block: it is longer than the context
        }
    }
    start = floor.max(rfind_in(text, "\n", floor, start).map_or(0, |i| i + 1));
    let mut end = text.len().min(at + context);
    let limit = text.len().min(at + CONTEXT_CHARS);
    if end < limit {
        end = find_in(text, "\n", end, limit).unwrap_or(limit);
    }
    (start, end)
}

/// The cut asked for, then breaks between words at growing distances, then line ends.
fn candidates(text: &[char], at: usize, start: usize, end: usize, keep: Keep) -> Vec<usize> {
    let mut out = vec![at];
    let (words, lines): (Vec<usize>, Vec<usize>) = match keep {
        Keep::Head => {
            let words: Vec<usize> = (start..at.min(text.len()))
                .filter(|&i| break_char(text[i]))
                .map(|i| i + 1)
                .rev()
                .collect();
            let lines = words
                .iter()
                .copied()
                .filter(|&c| text[c - 1] == '\n')
                .collect();
            (words, lines)
        }
        Keep::Tail => {
            let words: Vec<usize> = (at..end.min(text.len()))
                .filter(|&i| break_char(text[i]))
                .collect();
            let lines = words.iter().copied().filter(|&c| text[c] == '\n').collect();
            (words, lines)
        }
    };
    let head = |v: &[usize]| v[..v.len().min(4)].to_vec();
    let rest = |v: &[usize]| v[v.len().min(4)..].to_vec();
    for cuts in [head(&words), head(&lines), rest(&words), rest(&lines)] {
        let (mut step, mut index) = (1, 0);
        for _ in 0..MAX_STEPS {
            if index >= cuts.len() {
                break;
            }
            out.push(cuts[index]);
            index += step;
            step += index / 4;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_cut() {
        let hide = |s: &str| s.replace("abcdef", "***");
        assert_eq!(hidden_head("品 abcdef end", 5, &hide), "品 ");
        assert_eq!(hidden_tail("品 abcdef end", 7, &hide), " end");
        assert_eq!(hidden_head("plain text", 5, &hide), "plain");
        assert!(hidden_near("x abcdef", 3, &hide));
        assert_eq!(seal("key abc", "def tail", " more", &hide), " tail");
        assert_eq!(join_cut("a\x1b[1mb", "|", "abcdef", true, &hide), "ab|***");
    }

    #[test]
    fn candidates_step_through_breaks() {
        let text: Vec<char> = "a b c d e f g\nh".chars().collect();
        let cuts = candidates(&text, 14, 0, 15, Keep::Head);
        assert_eq!(&cuts[..5], &[14, 14, 12, 10, 8]);
    }
}
