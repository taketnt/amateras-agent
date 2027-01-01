//! Recognize built-in reference syntax without opening a file or URL.
use std::path::Path;
const QUOTES: [char; 3] = ['\x60', '"', '\''];
pub fn format_reference_value(s: &str) -> String {
    if s.chars()
        .any(|c| c.is_whitespace() || "()[]{}<>".contains(c) || QUOTES.contains(&c))
    {
        if let Some(q) = QUOTES.into_iter().find(|&c| !s.contains(c)) {
            return format!("{q}{s}{q}");
        }
    }
    s.into()
}
pub struct ContextReference<'a> {
    pub raw: &'a str,
    pub kind: &'a str,
    pub target: &'a str,
    pub start: usize,
    pub end: usize,
    pub lines: Option<(u64, u64)>,
}
fn word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}
fn range(s: &str) -> Option<(u64, u64)> {
    let (first, last) = s.split_once('-').unwrap_or((s, s));
    Some((first.parse().ok()?, last.parse().ok()?))
}
fn value_end(s: &str) -> usize {
    if let Some(q) = s.chars().next().filter(|q| QUOTES.contains(q)) {
        if let Some(i) = s[1..].find([q, '\n']) {
            if i > 0 && s.as_bytes()[i + 1] == q as u8 {
                let end = i + 2;
                if let Some(tail) = s[end..].strip_prefix(':') {
                    let n = tail
                        .bytes()
                        .take_while(|b| b.is_ascii_digit() || *b == b'-')
                        .count();
                    if range(&tail[..n]).is_some() {
                        return end + 1 + n;
                    }
                }
                return end;
            }
        }
    }
    s.find(char::is_whitespace).unwrap_or(s.len())
}
pub fn parse_context_references(text: &str) -> Vec<ContextReference<'_>> {
    let mut refs = vec![];
    let mut end = 0;
    for (start, _) in text.match_indices('@') {
        if start < end
            || text[..start]
                .chars()
                .next_back()
                .is_some_and(|c| word(c) || c == '/')
        {
            continue;
        }
        let tail = &text[start + 1..];
        if let Some(kind) = ["diff", "staged"]
            .into_iter()
            .find(|k| tail.strip_prefix(*k).is_some_and(|s| !s.starts_with(word)))
        {
            end = start + 1 + kind.len();
            refs.push(ContextReference {
                raw: &text[start..end],
                kind,
                target: "",
                start,
                end,
                lines: None,
            });
            continue;
        }
        let Some(kind) = ["file", "folder", "git", "url"]
            .into_iter()
            .find(|k| tail.strip_prefix(*k).is_some_and(|s| s.starts_with(':')))
        else {
            continue;
        };
        let v = &tail[kind.len() + 1..];
        let n = value_end(v);
        if n == 0 {
            continue;
        }
        end = start + kind.len() + 2 + n;
        let mut target = v[..n].trim_end_matches([',', '.', ';', '!', '?']);
        for (l, r) in [('(', ')'), ('[', ']'), ('{', '}')] {
            let excess = target
                .matches(r)
                .count()
                .saturating_sub(target.matches(l).count());
            for _ in 0..excess {
                if let Some(s) = target.strip_suffix(r) {
                    target = s
                } else {
                    break;
                }
            }
        }
        let mut lines = None;
        if kind == "file" {
            if let Some((path, numbers)) = target.rsplit_once(':') {
                if let Some(pair) = range(numbers) {
                    lines = Some(pair);
                    target = path
                }
            }
        }
        if target.len() >= 2
            && target.starts_with(QUOTES)
            && target.as_bytes().first() == target.as_bytes().last()
        {
            target = &target[1..target.len() - 1]
        }
        refs.push(ContextReference {
            raw: &text[start..end],
            kind,
            target,
            start,
            end,
            lines,
        })
    }
    refs
}
pub fn render_reference_chips(text: &str, visible: impl Fn(&Path) -> bool) -> String {
    let mut result = text.to_owned();
    for r in parse_context_references(text).into_iter().rev() {
        let p = Path::new(r.target);
        if r.kind == "file" && p.is_absolute() && !visible(p) {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or_default();
            result.replace_range(r.start..r.end, &r.raw[6..].replacen(r.target, name, 1));
        }
    }
    result
}

pub fn lookup_openers(key: &str) -> Option<&'static str> {
    match key {
        ")" => Some("("),
        "]" => Some("["),
        "}" => Some("{"),
        _ => None,
    }
}

crate::native::patterns::compiled!(WHITESPACE_PATTERN, r#"\s"#);

crate::native::inputs::fields! {
    Payload {
        error,
        results => [],
    }
}

pub const MAX_EXPANDED_REFERENCES: usize = 16;
pub const LINE_COUNT_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_QUIET_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
pub const OUTPUT_CAP_EXCEEDED_RETURNCODE: usize = 137;

crate::native::inputs::required! {
    Entry {
        host_path,
    }
    Page {
        error,
    }
    Payload {
        error,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Page {
        content_or_raw_content ["content", "raw_content"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Page {
        blocked_by_policy,
        content,
        raw_content || "",
    }
}

crate::native::inputs::checks! {
    Page {
        has_blocked_by_policy ["blocked_by_policy"] truthy,
    }
    Payload {
        has_error ["error"] truthy,
    }
}

crate::native::inputs::normalized! {
    Page {
        raw_content_strip ["raw_content"] trim false true => "",
    }
}
