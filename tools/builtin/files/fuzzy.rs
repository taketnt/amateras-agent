//! Conservative replacement. Ambiguous or similarity-only edits require a new exact target.
use super::{
    escapes::maybe_correct_escape_drift,
    models::{ending_of_line_at, gutter, with_local_line_endings},
};
pub struct Replacement {
    pub content: String,
    pub count: usize,
    pub strategy: &'static str,
    pub correction: Option<&'static str>,
}
pub fn unicode_normalize(s: &str) -> String {
    s.replace(['“', '”'], "\"")
        .replace(['’', '‘'], "'")
        .replace('—', "--")
        .replace(['–', '−'], "-")
        .replace('…', "...")
        .replace(['\u{a0}', '\u{202f}', '\u{205f}', '\u{3000}'], " ")
        .replace(|c: char| ('\u{2000}'..='\u{200a}').contains(&c), " ")
}
pub fn is_already_applied(content: &str, old: &str, new: &str) -> bool {
    !new.trim().is_empty() && content.contains(new) && !content.contains(old)
}
fn line_key(text: &str, mode: &str) -> String {
    match mode {
        "whitespace_normalized" => text.split_whitespace().collect::<Vec<_>>().join(" "),
        "unicode_normalized" => unicode_normalize(text.trim()),
        "escape_normalized" => text
            .trim()
            .replace("\\t", "\t")
            .replace("\\\"", "\"")
            .replace("\\'", "'"),
        _ => text.trim().into(),
    }
}
type Matches = (Vec<(usize, usize)>, &'static str);
fn locate(text: &str, pattern: &str) -> Result<Matches, &'static str> {
    let mut spans = vec![];
    for (start, _) in text.match_indices(pattern) {
        if spans.len() >= 100_000 {
            return Err("too many matches");
        }
        spans.push((start, start + pattern.len()));
    }
    if !spans.is_empty() {
        return Ok((spans, "exact"));
    }
    if text.len() > 8_000_000 || text.lines().take(200_001).count() > 200_000 {
        return Err("use an exact target for large files");
    }
    let mut pos = 0;
    let rows: Vec<_> = text
        .split_inclusive('\n')
        .map(|line| {
            let start = pos;
            pos += line.len();
            (start, line.trim_end_matches(['\r', '\n']))
        })
        .collect();
    for mode in [
        "line_trimmed",
        "whitespace_normalized",
        "escape_normalized",
        "trimmed_boundary",
        "unicode_normalized",
    ] {
        let needle = if mode == "trimmed_boundary" {
            pattern.trim_matches(['\r', '\n'])
        } else {
            pattern
        };
        let expected: Vec<_> = needle.lines().map(|s| line_key(s, mode)).collect();
        if expected.is_empty() || expected.len() > rows.len() {
            continue;
        }
        let keys: Vec<_> = rows.iter().map(|row| line_key(row.1, mode)).collect();
        let mut table = vec![0; expected.len()];
        let mut j = 0;
        for i in 1..expected.len() {
            while j > 0 && expected[i] != expected[j] {
                j = table[j - 1];
            }
            if expected[i] == expected[j] {
                j += 1;
            }
            table[i] = j;
        }
        j = 0;
        for (i, k) in keys.iter().enumerate() {
            while j > 0 && *k != expected[j] {
                j = table[j - 1];
            }
            if *k == expected[j] {
                j += 1;
            }
            if j == expected.len() {
                let start = rows[i + 1 - j].0;
                let end = if needle.ends_with('\n') {
                    rows.get(i + 1).map_or(text.len(), |r| r.0)
                } else {
                    rows[i].0 + rows[i].1.len()
                };
                spans.push((start, end));
                j = table[j - 1];
            }
        }
        if !spans.is_empty() {
            return Ok((spans, mode));
        }
    }
    Err("target not found")
}
fn reindent(replacement: &str, original: &str) -> String {
    let leading = |s: &str| s.len() - s.trim_start_matches([' ', '\t']).len();
    let original = &original[..leading(original)];
    let prefix = &replacement[..leading(replacement)];
    if original == prefix {
        return replacement.into();
    }
    replacement
        .split_inclusive('\n')
        .map(|line| {
            if line.trim().is_empty() {
                line.into()
            } else {
                format!("{original}{}", line.strip_prefix(prefix).unwrap_or(line))
            }
        })
        .collect()
}
pub fn fuzzy_find_and_replace(
    content: &str,
    old: &str,
    new: &str,
    all: bool,
) -> Result<Replacement, &'static str> {
    if old.trim().is_empty() {
        return Err("nonblank target required");
    }
    let (a, b, correction) = maybe_correct_escape_drift(old, new, content)?;
    if a == b {
        return Err("identical replacement");
    }
    let (spans, strategy) = match locate(content, &a) {
        Ok(v) => v,
        Err("target not found") if a.lines().all(|s| gutter(s.trim_start()).is_some()) => {
            if b.lines().any(|s| gutter(s.trim_start()).is_some()) {
                return Err("remove line numbers from replacement");
            }
            let stripped = a
                .lines()
                .filter_map(|s| gutter(s.trim_start()))
                .collect::<Vec<_>>()
                .join("\n");
            if stripped.trim().is_empty() {
                return Err("empty numbered target");
            }
            let (spans, _) = locate(content, &stripped)?;
            (spans, "gutter_stripped")
        }
        Err(e) => return Err(e),
    };
    if spans.len() > 1 && !all {
        return Err("ambiguous target");
    }
    if spans.len().saturating_mul(b.len()) > super::native::MAX_BYTES {
        return Err("replacement exceeds limit");
    }
    let mut result = String::new();
    let mut pos = 0;
    for &(start, end) in &spans {
        if start < pos {
            return Err("overlapping matches");
        }
        let matched = &content[start..end];
        let adjusted = if strategy == "exact" {
            b.clone()
        } else {
            reindent(&b, matched)
        };
        result.push_str(&content[pos..start]);
        result.push_str(&with_local_line_endings(
            matched,
            &adjusted,
            ending_of_line_at(content, start),
        ));
        if result.len() > super::native::MAX_BYTES {
            return Err("replacement exceeds limit");
        }
        pos = end;
    }
    result.push_str(&content[pos..]);
    Ok(Replacement {
        content: result,
        count: spans.len(),
        strategy,
        correction,
    })
}
pub const ORDERED_SIMILARITY_STRATEGIES: &[&str] = &["block_anchor", "context_aware"];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_and_mixed() {
        assert!(fuzzy_find_and_replace("a\na", "a", "b", false).is_err());
        assert_eq!(
            fuzzy_find_and_replace("  a\r\n  b\n", "a\nb", "c\nd", false)
                .unwrap()
                .content,
            "  c\r\n  d\n"
        );
    }
}
