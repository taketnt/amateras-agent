use super::redaction::as_read::invisible;
pub fn strip_shadow(text: &str) -> String {
    let plain = crate::utils::text::strip_ansi(text);
    plain
        .chars()
        .filter(|&ch| !invisible(ch) && ch != '\r')
        .collect()
}
/// A split secret is replaced as a unit, preserving unrelated lines.
pub fn protect(text: &str, mask: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let shadow = strip_shadow(line);
        if shadow != line && mask(&shadow) != shadow {
            out.push_str("***");
            if line.ends_with('\n') {
                out.push('\n')
            }
        } else {
            out.push_str(&mask(line))
        }
    }
    out
}

use crate::native::pyre::{pattern, Match, Pattern};

pattern!(
    pub CONTROL_CHARS_RE,
    r"[\x00-\x1f\x7f\u200b-\u200f\u2028-\u202f\u2060\ufeff]"
);
const CSI_SEQ: &str = r"(?:\x1b\[|\x9b)[\x30-\x3f]*[\x20-\x2f]*[\x40-\x7e]|\x1b(?:[\x20-\x2f]+[\x30-\x7e]|[NO][^\x00-\x1f\x7f]|[78=>M])";
pattern!(pub CSI_SEQ_RE, CSI_SEQ);
// everything strip_shadow removes
pattern!(
    pub NOISE_RE,
    format!(r"{CSI_SEQ}|[\x00-\x1f\x7f\u200b-\u200f\u2028-\u202f\u2060\ufeff]")
);

fn token_body_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/')
}

/// `index[k]`: where the `k`-th byte kept by `strip_shadow_spans` stood in the original text.
/// Holds one entry per run of kept bytes instead of one per byte.
#[derive(Default)]
pub struct LiveIndex {
    kept: Vec<usize>,
    original: Vec<usize>,
    length: usize,
}

impl LiveIndex {
    pub fn add_run(&mut self, start: usize, end: usize) {
        if start < end {
            self.kept.push(self.length);
            self.original.push(start);
            self.length += end - start;
        }
    }

    pub fn len(&self) -> usize {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// `index[k]`; an index past the kept text is Python's IndexError.
    pub fn get(&self, k: usize) -> usize {
        assert!(k < self.length, "IndexError: {k}");
        let run = self.kept.partition_point(|&s| s <= k) - 1;
        self.original[run] + k - self.kept[run]
    }

    /// `bisect_left(index, x)`: the first `k` whose original position is at least `x`.
    fn bisect_left(&self, x: usize) -> usize {
        let (mut lo, mut hi) = (0, self.length);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.get(mid) < x {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

/// `(shadow, noise, orig_idx)`: `text` minus complete CSI sequences and lone control chars;
/// `noise[i]` is true for each stripped byte of `text`; `orig_idx` maps shadow -> text.
pub fn strip_shadow_spans(text: &str) -> (String, Vec<bool>, LiveIndex) {
    let mut noise = vec![false; text.len()];
    let mut orig_idx = LiveIndex::default();
    let mut pos = 0;
    for m in NOISE_RE.finditer(text) {
        let (start, end) = (m.start(), m.end());
        noise[start..end].fill(true);
        orig_idx.add_run(pos, start);
        pos = end;
    }
    orig_idx.add_run(pos, text.len());
    (NOISE_RE.sub_literal(text, "").into_owned(), noise, orig_idx)
}

fn live_chars(text: &str, start: usize, noise: &[bool]) -> String {
    text.char_indices()
        .filter(|(k, _)| !noise[start + k])
        .map(|(_, c)| c)
        .collect()
}

pub type SplitSkip<'a> = &'a dyn Fn(&Match<'_>, &str) -> bool;

/// Mask `prefix_re` tokens split by control chars or CSI sequences.
///
/// The original span is replaced only when its live chars are all token-body chars and it does
/// not run into a `KEY=` name, so a match never swallows prose. `sub_re` (default `prefix_re`)
/// finds the candidates; `skip(m, field)` drops the candidates the contiguous pass would keep,
/// judged on the live text up to the first tab or line break.
pub fn mask_control_split_tokens(
    text: &str,
    mask_fn: impl Fn(&str) -> String,
    prefix_re: &Pattern,
    sub_re: Option<&Pattern>,
    skip: Option<SplitSkip<'_>>,
    may_match: Option<&dyn Fn(&str) -> bool>,
) -> String {
    if CONTROL_CHARS_RE.search(text).is_none() && !text.contains('\u{9b}') {
        return text.to_owned();
    }
    if may_match.is_some_and(|f| !f(&NOISE_RE.sub_literal(text, ""))) {
        return text.to_owned();
    }
    let (shadow, noise, orig_idx) = strip_shadow_spans(text);
    if shadow.len() == text.len() {
        return text.to_owned();
    }
    let mut spans = Vec::new();
    let passes: Vec<(&Pattern, Option<SplitSkip<'_>>)> = match sub_re {
        Some(sub) => vec![(prefix_re, None), (sub, skip)],
        None => vec![(prefix_re, None)],
    };
    for (pattern, skip_fn) in passes {
        spans.extend(candidate_spans(
            text, &shadow, &noise, &orig_idx, pattern, prefix_re, skip_fn,
        ));
    }
    if spans.is_empty() {
        return text.to_owned();
    }
    if let Some(sub) = sub_re {
        for m in iter_with_swallowed(sub, text) {
            if skip.is_none_or(|f| !f(&m, m.group(1).unwrap_or_default())) {
                spans.push((m.start_of(1).unwrap_or(0), m.end_of(1).unwrap_or(0), true));
            }
        }
    }
    let mut out = String::new();
    let mut pos = 0;
    for (start, end, plain) in union(spans) {
        if !plain {
            out.push_str(&text[pos..start]);
            out.push_str(&mask_fn(&live_chars(&text[start..end], start, &noise)));
            pos = end;
        }
    }
    out.push_str(&text[pos..]);
    out
}

/// `(start, end, false)` spans of `text` to mask for each `pattern` match on `shadow`.
fn candidate_spans(
    text: &str,
    shadow: &str,
    noise: &[bool],
    orig_idx: &LiveIndex,
    pattern: &Pattern,
    prefix_re: &Pattern,
    skip: Option<SplitSkip<'_>>,
) -> Vec<(usize, usize, bool)> {
    let mut found = Vec::new();
    for m in iter_with_swallowed(pattern, shadow) {
        let (Some(body_start), Some(body_end)) = (m.start_of(1), m.end_of(1)) else {
            continue;
        };
        let mut body = &shadow[body_start..body_end];
        let start = orig_idx.get(body_start);
        let mut end = orig_idx.get(body_end - 1) + 1;
        let mut span = &text[start..end];
        if let Some(f) = skip {
            let field = span.split(['\t', '\n', '\r']).next().unwrap_or_default();
            if f(&m, &live_chars(field, start, noise)) {
                continue;
            }
        }
        if (span.contains('\n') || span.contains('\r')) && prefix_re.search(span).is_some() {
            let first_break = span.find(['\n', '\r']).unwrap_or(0);
            let line_end = orig_idx.bisect_left(start + first_break);
            body = &body[..line_end - body_start];
            end = orig_idx.get(line_end - 1) + 1;
            span = &text[start..end];
            let glued_left = start > 0 && noise[start - 1];
            if !(glued_left || noise[start..end].iter().any(|&n| n)) || !prefix_re.is_full(body) {
                continue;
            }
        }
        if span
            .trim_end_matches('=')
            .char_indices()
            .all(|(k, c)| noise[start + k] || token_body_char(c))
            && (end >= text.len() || text.as_bytes()[end] != b'=')
        {
            found.push((start, end, false));
        }
    }
    found
}

/// `pattern.finditer(text)` plus each match that starts inside a yielded one and runs past its end.
fn iter_with_swallowed<'t>(pattern: &Pattern, text: &'t str) -> Vec<Match<'t>> {
    let mut out = Vec::new();
    for m in pattern.finditer(text) {
        let (outer_start, outer_end) = (m.start_of(1).unwrap_or(0), m.end_of(1).unwrap_or(0));
        out.push(m);
        let mut pos = outer_start + text[outer_start..].chars().next().map_or(1, char::len_utf8);
        while let Some(inner) = (pos <= text.len())
            .then(|| pattern.search_from(text, pos))
            .flatten()
        {
            if inner.start_of(1).unwrap_or(0) >= outer_end {
                break;
            }
            if inner.end_of(1).unwrap_or(0) > outer_end {
                out.push(inner);
                break;
            }
            pos = inner.end_of(1).unwrap_or(0);
        }
    }
    out
}

/// Sorted `(start, end, flag)` spans with overlaps merged; a merged flag is `all` of its parts.
fn union(mut spans: Vec<(usize, usize, bool)>) -> Vec<(usize, usize, bool)> {
    spans.sort();
    let mut merged: Vec<(usize, usize, bool)> = Vec::new();
    for (start, end, flag) in spans {
        match merged.last_mut() {
            Some(last) if start < last.1 => {
                last.1 = last.1.max(end);
                last.2 = last.2 && flag;
            }
            _ => merged.push((start, end, flag)),
        }
    }
    merged
}

/// Mask every `sub_re` match (and swallowed one) that `skip` keeps out; overlapping matches are
/// masked as one span.
pub fn mask_prefix_matches(
    text: &str,
    mask_fn: impl Fn(&str) -> String,
    sub_re: &Pattern,
    skip: impl Fn(&Match<'_>) -> bool,
) -> String {
    let spans = iter_with_swallowed(sub_re, text)
        .into_iter()
        .filter(|m| !skip(m))
        .map(|m| (m.start_of(1).unwrap_or(0), m.end_of(1).unwrap_or(0), true))
        .collect();
    let mut out = String::new();
    let mut pos = 0;
    for (start, end, _) in union(spans) {
        out.push_str(&text[pos..start]);
        out.push_str(&mask_fn(&text[start..end]));
        pos = end;
    }
    out.push_str(&text[pos..]);
    out
}

#[cfg(test)]
mod upstream_split_tests {
    use super::*;

    pattern!(
        PREFIX,
        r"(?<![A-Za-z0-9])(sk-[A-Za-z0-9]{10,})(?![A-Za-z0-9])"
    );

    #[test]
    fn split_tokens_are_masked_from_the_shadow() {
        let mask = |t: &str| format!("<{t}>");
        assert_eq!(
            mask_control_split_tokens(
                "key sk-abc\x1bdefghijkl end",
                mask,
                &PREFIX,
                None,
                None,
                None
            ),
            "key <sk-abcdefghijkl> end"
        );
        assert_eq!(
            mask_control_split_tokens(
                "\x1b[32msk-abcdefghijkl\x1b[0m",
                mask,
                &PREFIX,
                None,
                None,
                None
            ),
            "\x1b[32m<sk-abcdefghijkl>\x1b[0m"
        );
        // No noise, nothing to do; a span running into `=` stays.
        assert_eq!(
            mask_control_split_tokens("sk-abcdefghijkl", mask, &PREFIX, None, None, None),
            "sk-abcdefghijkl"
        );
        assert_eq!(
            mask_control_split_tokens("sk-abc\u{200b}defghijkl=1", mask, &PREFIX, None, None, None),
            "sk-abc\u{200b}defghijkl=1"
        );
        assert_eq!(
            mask_prefix_matches("a sk-abcdefghijkl b", mask, &PREFIX, |_| false),
            "a <sk-abcdefghijkl> b"
        );
        let (shadow, noise, index) = strip_shadow_spans("a\x1b[1mb\u{200b}c");
        assert_eq!(shadow, "abc");
        assert_eq!(noise.iter().filter(|&&n| n).count(), 7);
        assert_eq!((index.get(0), index.get(1), index.get(2)), (0, 5, 9));
    }
}
