//! Python `re` patterns on a backtracking engine, so a ported module can keep upstream's expressions
//! verbatim. The translation covers the places where Python's syntax or meaning differs from
//! `fancy-regex`: a non-MULTILINE `$` also matches before a final newline, `\s` includes
//! U+001C..U+001F, `\Z` is the absolute end, IGNORECASE lets `i`/`I` match `ı` and `İ`, and a
//! character class treats `[`, `&&`, `--` and `~~` literally. Matching errors (the backtrack limit)
//! panic, as the Python call would raise; callers at a fail-closed boundary catch the unwind.
use fancy_regex::{Captures, Regex, RegexBuilder};
use std::borrow::Cow;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    pub ignorecase: bool,
    pub multiline: bool,
    pub dotall: bool,
}

pub const NONE: Flags = Flags {
    ignorecase: false,
    multiline: false,
    dotall: false,
};
pub const I: Flags = Flags {
    ignorecase: true,
    multiline: false,
    dotall: false,
};
pub const M: Flags = Flags {
    ignorecase: false,
    multiline: true,
    dotall: false,
};
pub const IM: Flags = Flags {
    ignorecase: true,
    multiline: true,
    dotall: false,
};

pub struct Pattern {
    source: String,
    search: Regex,
    anchored: Regex,
    full: Regex,
}

const BACKTRACK_LIMIT: usize = 50_000_000;

fn build(body: &str) -> Result<Regex, String> {
    RegexBuilder::new(body)
        .backtrack_limit(BACKTRACK_LIMIT)
        .build()
        .map_err(|e| e.to_string())
}

fn class_holds_i(class: &str) -> bool {
    // A literal i/I, or an ASCII range spanning one of them.
    let chars: Vec<char> = class.chars().collect();
    let mut k = 0;
    while k < chars.len() {
        if chars[k] == '\\' {
            k += 2;
            continue;
        }
        if k + 2 < chars.len() && chars[k + 1] == '-' && chars[k + 2] != ']' {
            let (lo, hi) = (chars[k], chars[k + 2]);
            if (lo..=hi).contains(&'i') || (lo..=hi).contains(&'I') {
                return true;
            }
            k += 3;
            continue;
        }
        if matches!(chars[k], 'i' | 'I') {
            return true;
        }
        k += 1;
    }
    false
}

fn push_escape(out: &mut String, c: char, in_class: bool) {
    match c {
        'Z' if !in_class => out.push_str(r"\z"),
        's' if in_class => out.push_str(r"\s\x1c-\x1f"),
        's' => out.push_str(r"[\s\x1c-\x1f]"),
        'S' if !in_class => out.push_str(r"[^\s\x1c-\x1f]"),
        c if c.is_ascii_alphanumeric() => {
            out.push('\\');
            out.push(c);
        }
        c => {
            use std::fmt::Write;
            let _ = write!(out, r"\x{{{:x}}}", c as u32);
        }
    }
}

/// The `fancy-regex` spelling of a Python pattern under `flags`.
pub fn translate(pattern: &str, flags: Flags) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' if i + 1 < chars.len() => {
                let next = chars[i + 1];
                if matches!(next, 'x' | 'u' | 'U') {
                    let width = match next {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    out.push('\\');
                    out.push(next);
                    out.extend(chars.iter().skip(i + 2).take(width));
                    i += 2 + width;
                    continue;
                }
                push_escape(&mut out, next, false);
                i += 2;
            }
            '[' => {
                let start = i;
                let mut j = i + 1;
                if chars.get(j) == Some(&'^') {
                    j += 1;
                }
                if chars.get(j) == Some(&']') {
                    j += 1;
                }
                while j < chars.len() && chars[j] != ']' {
                    j += if chars[j] == '\\' { 2 } else { 1 };
                }
                let body: String = chars[start + 1..j.min(chars.len())].iter().collect();
                out.push('[');
                let mut k = 0;
                let inner: Vec<char> = body.chars().collect();
                if inner.first() == Some(&'^') {
                    out.push('^');
                    k = 1;
                }
                if inner.get(k) == Some(&']') {
                    out.push_str(r"\]");
                    k += 1;
                }
                while k < inner.len() {
                    let ch = inner[k];
                    match ch {
                        '\\' if k + 1 < inner.len() => {
                            let next = inner[k + 1];
                            if matches!(next, 'x' | 'u' | 'U') {
                                let width = match next {
                                    'x' => 2,
                                    'u' => 4,
                                    _ => 8,
                                };
                                out.push('\\');
                                out.push(next);
                                out.extend(inner.iter().skip(k + 2).take(width));
                                k += 2 + width;
                                continue;
                            }
                            push_escape(&mut out, next, true);
                            k += 2;
                            continue;
                        }
                        '[' | '&' | '~' => {
                            out.push('\\');
                            out.push(ch);
                        }
                        '-' if inner.get(k + 1) == Some(&'-') => out.push_str(r"\-"),
                        _ => out.push(ch),
                    }
                    k += 1;
                }
                if flags.ignorecase && class_holds_i(&body) {
                    out.push_str("ıİ");
                }
                out.push(']');
                i = j + 1;
            }
            '(' if chars.get(i + 1) == Some(&'?') && group_head(&chars[i..]).is_some() => {
                let (len, text) = group_head(&chars[i..]).unwrap_or_default();
                out.push_str(&text);
                i += len;
            }
            '(' if chars.get(i + 1) == Some(&'?') && chars.get(i + 2) == Some(&'#') => {
                // A comment group: Python skips it, the Rust parser rejects it.
                let mut j = i + 3;
                while j < chars.len() && chars[j] != ')' {
                    j += 1;
                }
                i = j + 1;
            }
            '$' if !flags.multiline => {
                out.push_str(r"(?=\n?\z)");
                i += 1;
            }
            '{' => {
                // Python reads a brace that does not open a quantifier as a literal.
                let rest: String = chars[i + 1..].iter().take(24).collect();
                let quantifier = rest.find('}').is_some_and(|end| {
                    let inside = &rest[..end];
                    !inside.is_empty()
                        && inside.chars().all(|c| c.is_ascii_digit() || c == ',')
                        && inside.matches(',').count() <= 1
                        && inside != ","
                });
                out.push_str(if quantifier { "{" } else { r"\{" });
                i += 1;
            }
            'i' | 'I' if flags.ignorecase => {
                out.push_str("[iIıİ]");
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// A group opening whose names and flag letters are copied as written, not rewritten as pattern
/// text: `(?P<name>`, `(?P=name)`, inline flags (`(?i)`, `(?m:`), and `(?(name)` (which
/// fancy-regex spells `(?(<name>)`). Returns its length in `chars` and its translation.
fn group_head(chars: &[char]) -> Option<(usize, String)> {
    let text: String = chars.iter().take(64).collect();
    let name_end = |from: usize, close: char| {
        let rest = &text[from..];
        let end = rest.find(close)?;
        let name = &rest[..end];
        (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_'))
            .then_some(from + end + close.len_utf8())
    };
    if text.starts_with("(?P<") {
        let end = name_end(4, '>')?;
        return Some((text[..end].chars().count(), text[..end].to_owned()));
    }
    if text.starts_with("(?P=") {
        let end = name_end(4, ')')?;
        return Some((text[..end].chars().count(), text[..end].to_owned()));
    }
    if text.starts_with("(?(") {
        let end = name_end(3, ')')?;
        let name = &text[3..end - 1];
        let head = if name.chars().all(|c| c.is_ascii_digit()) {
            text[..end].to_owned()
        } else {
            format!("(?(<{name}>)")
        };
        return Some((text[..end].chars().count(), head));
    }
    let flags: String = text[2..]
        .chars()
        .take_while(|c| "aiLmsux-".contains(*c))
        .collect();
    let after = text[2 + flags.len()..].chars().next()?;
    (!flags.is_empty() && matches!(after, ':' | ')'))
        .then(|| (3 + flags.len(), text[..3 + flags.len()].to_owned()))
}

fn prefix(flags: Flags) -> String {
    let mut s = String::from("(?");
    if flags.ignorecase {
        s.push('i');
    }
    if flags.multiline {
        s.push('m');
    }
    if flags.dotall {
        s.push('s');
    }
    if s.len() == 2 {
        String::new()
    } else {
        s.push(')');
        s
    }
}

pub struct Match<'t> {
    caps: Captures<'t>,
    text: &'t str,
}

impl<'t> Match<'t> {
    /// `m.group(i)`; None for a group that did not take part.
    pub fn group(&self, i: usize) -> Option<&'t str> {
        self.caps.get(i).map(|m| m.as_str())
    }
    pub fn named(&self, name: &str) -> Option<&'t str> {
        self.caps.name(name).map(|m| m.as_str())
    }
    /// `m.group(0)`.
    pub fn all(&self) -> &'t str {
        self.caps.get(0).map_or("", |m| m.as_str())
    }
    pub fn start(&self) -> usize {
        self.caps.get(0).map_or(0, |m| m.start())
    }
    pub fn end(&self) -> usize {
        self.caps.get(0).map_or(0, |m| m.end())
    }
    pub fn start_of(&self, i: usize) -> Option<usize> {
        self.caps.get(i).map(|m| m.start())
    }
    pub fn end_of(&self, i: usize) -> Option<usize> {
        self.caps.get(i).map(|m| m.end())
    }
    pub fn start_named(&self, name: &str) -> Option<usize> {
        self.caps.name(name).map(|m| m.start())
    }
    pub fn end_named(&self, name: &str) -> Option<usize> {
        self.caps.name(name).map(|m| m.end())
    }
    /// `m.groups()`: every group after 0.
    pub fn groups(&self) -> Vec<Option<&'t str>> {
        (1..self.caps.len()).map(|i| self.group(i)).collect()
    }
    /// `m.string`.
    pub fn string(&self) -> &'t str {
        self.text
    }
}

fn expect<T>(result: Result<T, fancy_regex::Error>, source: &str) -> T {
    result.unwrap_or_else(|e| panic!("regex {source:?} failed: {e}"))
}

impl Pattern {
    pub fn new(pattern: &str, flags: Flags) -> Result<Self, String> {
        let body = translate(pattern, flags);
        let head = prefix(flags);
        Ok(Self {
            source: pattern.to_owned(),
            search: build(&format!("{head}{body}"))?,
            anchored: build(&format!(r"{head}\A(?:{body})"))?,
            full: build(&format!(r"{head}\A(?:{body})\z"))?,
        })
    }

    /// For the fixed expressions of a ported module.
    pub fn compile(pattern: &str, flags: Flags) -> Self {
        Self::new(pattern, flags).unwrap_or_else(|e| panic!("pattern {pattern:?}: {e}"))
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// `pattern.search(text)`.
    pub fn search<'t>(&self, text: &'t str) -> Option<Match<'t>> {
        self.search_from(text, 0)
    }

    /// `pattern.search(text, pos)`.
    pub fn search_from<'t>(&self, text: &'t str, pos: usize) -> Option<Match<'t>> {
        expect(self.search.captures_from_pos(text, pos), &self.source)
            .map(|caps| Match { caps, text })
    }

    pub fn is_search(&self, text: &str) -> bool {
        expect(self.search.is_match(text), &self.source)
    }

    /// `pattern.match(text)`.
    pub fn matches<'t>(&self, text: &'t str) -> Option<Match<'t>> {
        expect(self.anchored.captures(text), &self.source).map(|caps| Match { caps, text })
    }

    /// `pattern.match(text, pos)`: a match that starts exactly at `pos`. The leftmost match from
    /// `pos` starts there whenever one can, so it is the one Python finds.
    pub fn match_at<'t>(&self, text: &'t str, pos: usize) -> Option<Match<'t>> {
        self.search_from(text, pos).filter(|m| m.start() == pos)
    }

    /// `pattern.fullmatch(text)`.
    pub fn fullmatch<'t>(&self, text: &'t str) -> Option<Match<'t>> {
        expect(self.full.captures(text), &self.source).map(|caps| Match { caps, text })
    }

    pub fn is_full(&self, text: &str) -> bool {
        expect(self.full.is_match(text), &self.source)
    }

    /// `pattern.finditer(text)`: non-overlapping matches, an empty match advancing one character.
    pub fn finditer<'t>(&self, text: &'t str) -> Vec<Match<'t>> {
        let mut found = Vec::new();
        let mut pos = 0;
        while pos <= text.len() {
            let Some(m) = self.search_from(text, pos) else {
                break;
            };
            let (start, end) = (m.start(), m.end());
            found.push(m);
            pos = if end > start {
                end
            } else {
                match text[end..].chars().next() {
                    Some(c) => end + c.len_utf8(),
                    None => break,
                }
            };
        }
        found
    }

    /// `pattern.sub(callback, text)`.
    pub fn sub<'t>(
        &self,
        text: &'t str,
        mut replace: impl FnMut(&Match<'t>) -> String,
    ) -> Cow<'t, str> {
        let mut out = String::new();
        let mut last = 0;
        let mut changed = false;
        let mut pos = 0;
        while pos <= text.len() {
            let Some(m) = self.search_from(text, pos) else {
                break;
            };
            let (start, end) = (m.start(), m.end());
            out.push_str(&text[last..start]);
            out.push_str(&replace(&m));
            changed = true;
            last = end;
            pos = if end > start {
                end
            } else {
                match text[end..].chars().next() {
                    Some(c) => {
                        out.push(c);
                        last = end + c.len_utf8();
                        end + c.len_utf8()
                    }
                    None => break,
                }
            };
        }
        if !changed {
            return Cow::Borrowed(text);
        }
        out.push_str(&text[last..]);
        Cow::Owned(out)
    }

    /// `pattern.sub(literal, text)` for a replacement without group references.
    pub fn sub_literal<'t>(&self, text: &'t str, replacement: &str) -> Cow<'t, str> {
        self.sub(text, |_| replacement.to_owned())
    }
}

/// Python's `str.casefold` wherever its result can equal or end in ASCII text: the characters whose full
/// case folding is ASCII (`ß`, `ẞ`, `ſ`, the Kelvin sign and the Latin ligatures) fold as Python folds
/// them, and every other character is lowercased.
pub fn casefold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            'ß' | 'ẞ' => out.push_str("ss"),
            'ſ' => out.push('s'),
            '\u{fb00}' => out.push_str("ff"),
            '\u{fb01}' => out.push_str("fi"),
            '\u{fb02}' => out.push_str("fl"),
            '\u{fb03}' => out.push_str("ffi"),
            '\u{fb04}' => out.push_str("ffl"),
            '\u{fb05}' | '\u{fb06}' => out.push_str("st"),
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// Python's `str.splitlines(keepends)`: breaks at `\n`, `\r`, `\r\n`, `\v`, `\f`, `\x1c`-`\x1e`,
/// `\x85`, U+2028 and U+2029; no empty piece after a final break.
pub fn splitlines(text: &str, keepends: bool) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut iter = text.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if !matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            continue;
        }
        let mut end = i + c.len_utf8();
        if c == '\r' && iter.peek().is_some_and(|(_, n)| *n == '\n') {
            iter.next();
            end += 1;
        }
        out.push(&text[start..if keepends { end } else { i }]);
        start = end;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// `re.escape`: every character outside `[A-Za-z0-9_]` escaped.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii() {
            out.push(c);
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

/// A fixed pattern compiled on first use.
macro_rules! pattern {
    ($vis:vis $name:ident, $expression:expr) => {
        $crate::native::pyre::pattern!($vis $name, $expression, $crate::native::pyre::NONE);
    };
    ($vis:vis $name:ident, $expression:expr, $flags:expr) => {
        $vis static $name: std::sync::LazyLock<$crate::native::pyre::Pattern> =
            std::sync::LazyLock::new(|| {
                $crate::native::pyre::Pattern::compile(&$expression, $flags)
            });
    };
}
pub(crate) use pattern;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_end_anchor_whitespace_and_case() {
        let end = Pattern::compile(r"ab$", NONE);
        assert!(end.is_search("ab\n"));
        assert!(!end.is_search("ab\n\n"));
        assert!(Pattern::compile(r"ab\Z", NONE).search("ab\n").is_none());
        assert!(Pattern::compile(r"^b$", M).is_search("a\nb\nc"));
        assert!(Pattern::compile(r"a\sb", NONE).is_search("a\u{1f}b"));
        assert!(Pattern::compile(r"a[\s]b", NONE).is_search("a\u{1c}b"));
        assert!(!Pattern::compile(r"a\Sb", NONE).is_search("a\u{1d}b"));
        for text in ["ı", "İ", "I", "i"] {
            assert!(Pattern::compile("i", I).is_full(text), "{text}");
            assert!(Pattern::compile("[a-z]", I).is_full(text), "{text}");
        }
        assert!(Pattern::compile("k", I).is_full("\u{212a}"));
        assert!(Pattern::compile("s", I).is_full("\u{17f}"));
    }

    #[test]
    fn literal_braces_classes_and_comments() {
        assert!(Pattern::compile(r"\$ENV\{", NONE).is_full("$ENV{"));
        assert!(Pattern::compile(r"a{b}", NONE).is_full("a{b}"));
        assert!(Pattern::compile(r"a{,2}", NONE).is_full("aa"));
        assert!(Pattern::compile(r"[[]", NONE).is_full("["));
        assert!(Pattern::compile(r"[a&&b]", NONE).is_full("&"));
        assert!(Pattern::compile(r"[~~]", NONE).is_full("~"));
        assert!(Pattern::compile(r"[]a]", NONE).is_full("]"));
        assert!(Pattern::compile(r"a(?#note)b", NONE).is_full("ab"));
        assert!(Pattern::compile(r"a\ b", NONE).is_full("a b"));
        assert!(Pattern::compile(r"\x1b\[\u001b", NONE).is_full("\u{1b}[\u{1b}"));
    }

    #[test]
    fn sub_follows_python_empty_match_rules() {
        let p = Pattern::compile(r"x*", NONE);
        assert_eq!(p.sub_literal("abxd", "-"), "-a-b--d-");
        let q = Pattern::compile(r"(?P<w>b)(?P=w)?", NONE);
        assert_eq!(
            q.sub("abbcb", |m| m.named("w").unwrap().to_uppercase()),
            "aBcB"
        );
        assert_eq!(p.finditer("ax").len(), 3);
        assert_eq!(escape("a.b-c é"), r"a\.b\-c\ é");
        assert_eq!(
            splitlines("a\r\nb\x0bc\u{2028}", true),
            ["a\r\n", "b\x0b", "c\u{2028}"]
        );
        assert_eq!(splitlines("a\n\nb", false), ["a", "", "b"]);
        assert_eq!(
            casefold("PAẞ ſecret \u{fb06}ORE Kelvin\u{212a}"),
            "pass secret store kelvink"
        );
        let m = Pattern::compile(r"(a)(b)?", NONE).search("xa").unwrap();
        assert_eq!(m.groups(), vec![Some("a"), None]);
        assert_eq!((m.start(), m.string()), (1, "xa"));
        assert!(Pattern::compile(r"b", NONE).matches("ab").is_none());
        assert!(Pattern::compile(r"sk-[a-z](?:\.?[a-z]){2,}+", NONE).is_full("sk-abc"));
        // Group names, inline flags and named conditionals are not pattern text.
        let cond = Pattern::compile(r"(?P<sig>x)?(?(sig)y|z)(?P=sig)?", I);
        assert!(cond.is_full("xyx") && cond.is_full("z") && !cond.is_full("xz"));
        assert!(Pattern::compile(r"(?m:^)a(?i:B)", NONE).is_full("ab"));
    }
}
