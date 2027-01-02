use crate::utils::text::strip_ansi;
pub type Hide<'a> = dyn Fn(&str) -> Result<String, &'static str> + 'a;

pub fn invisible(c: char) -> bool {
    matches!(c as u32,0..=8|11|12|14..=31|127..=159|0xad|0x34f|0x61c|0x115f|0x1160|0x17b4|0x17b5|0x180b..=0x180f|0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x206f|0x3164|0xfe00..=0xfe0f|0xfeff|0xffa0|0xfff0..=0xfff8|0xe0000..=0xe0fff)
}
/// Only SGR color escapes are unambiguously presentation-only. Reject cursor rewrites.
pub fn normalize(text: &str) -> Result<String, &'static str> {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x08' || (c == '\r' && !chars.as_str().starts_with('\n')) {
            return Err("ambiguous terminal overwrite");
        }
        if c == '\x1b' || c == '\u{9b}' {
            if c == '\x1b' && chars.next() != Some('[') {
                return Err("unsupported terminal escape");
            }
            if chars.find(|c| !c.is_ascii_digit() && !matches!(*c, ';' | ':')) != Some('m') {
                return Err("unsupported cursor control");
            }
        } else if matches!(c as u32, 0x80..=0x9f) {
            return Err("unsupported control character");
        }
    }
    Ok(strip_ansi(text)
        .chars()
        .filter(|&c| !invisible(c))
        .collect())
}
/// The settled-record form used by the current callers: refuses text whose cursor moves could
/// hide what a reader sees, instead of rendering it as `as_read` does.
pub fn as_read_checked(text: &str, hide: &Hide<'_>) -> Result<String, &'static str> {
    let plain = normalize(text)?;
    let mut result = hide(&plain)?;
    for _ in 0..4 {
        let again = hide(&normalize(&result)?)?;
        if again == result {
            return Ok(result);
        }
        result = again;
    }
    Err("masking did not stabilize")
}
#[test]
fn hidden_boundaries() {
    assert_eq!(
        as_read_checked(
            "abc\u{200b}\x1b[31mdef",
            &|s| Ok(s.replace("abcdef", "***"))
        )
        .unwrap(),
        "***"
    );
    assert!(normalize("ab\rc").is_err());
}

/// Render a complete, settled record with a profile-specific secret snapshot.
pub fn redact_record(
    text: &str,
    exact: &super::exact_stream::ExactValueStreamScrubber,
    prefixes: &[&str],
) -> Result<String, &'static str> {
    let plain = exact.redact_exact_values(text)?;
    as_read_checked(&plain, &|s| {
        let exact_text = exact.redact_exact_values(s)?;
        let fields = super::field_dumps::redact_labelled_fields_strict(&exact_text)?;
        super::prefix_matcher::mask_prefixes(&fields, prefixes)
    })
}
#[test]
fn registered_values_are_hidden_after_ansi_normalization() {
    let scrub =
        super::exact_stream::ExactValueStreamScrubber::new(&["abcdEFGH".into()], &[]).unwrap();
    let s = redact_record("result abcd\x1b[32mEFGH", &scrub, &[]).unwrap();
    assert!(!s.contains("abcd"));
    assert!(!s.contains("EFGH"));
}

pub const ORDERED_KEY_BLOCK_CUES: &[&str] = &["PRIVATE KEY", "Private-Lines:"];

pub const ALWAYS_WHOLE_CHARS: usize = 20_000;
pub const MAX_COLUMN: usize = 1_000;

use crate::native::pyre::{pattern, Flags, Pattern, NONE};

// Characters that show nothing (Unicode Default_Ignorable_Code_Point) plus control characters but tab and line ends.
const INVISIBLE: &str = r"\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u202a-\u202e\u2060-\u206f\u3164\ufe00-\ufe0f\ufeff\uffa0\ufff0-\ufff8\U000e0000-\U000e0fff";
pattern!(INVISIBLE_RE, format!("[{INVISIBLE}]"));
pattern!(NOISE_RE, format!(r"[{INVISIBLE}]|\r(?!\n|\Z)"));
// What moves the cursor inside a line, so that later text overwrites or joins earlier text.
pattern!(MOVES_RE, r"[\x08\r]|(?:\x1b\[|\x9b)[0-9;]*[CDGKPX`a]");
pattern!(CURSOR_RE, r"(?:\x1b\[|\x9b)[0-9;]*[CDGPX`a]");
pattern!(
    STEP_RE,
    r"(?:\x1b\[|\x9b)([0-9]*)[0-9;]*([CDGKPX`a])|([\x08\r])|([^\x1b\x9b\x08\r]+)|.",
    Flags {
        dotall: true,
        ..NONE
    }
);
pattern!(OSC_RE, r"(?:\x1b\]|\x9d)[\s\S]*?(?:\x07|\x1b\\|\x9c)");
pattern!(STRING_RE, r"\x1b[PX^_][\s\S]*?\x1b\\");
pattern!(
    ESCAPE_RE,
    r"(?:\x1b\[|\x9b)[0-?]*[ -/]*[@-~]|\x1b(?:[ -/]+[0-~]|[0-~])"
);

/// How a noisy line reads: without its codes, or as a terminal renders its cursor moves.
type Read = fn(&str) -> String;

/// Make `hide(text)` also hide what only shows once the control codes in `text` are gone.
/// Upstream wraps the hiding function; here the text and the function are passed together.
pub fn as_read(text: &str, hide: &dyn Fn(&str) -> String) -> String {
    let out = hide(text);
    if !has_noise(text) {
        return out;
    }
    let mut before: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let mut after: Vec<String> = out.split('\n').map(str::to_owned).collect();
    if before.len() != after.len() {
        // a key block became one line: only the whole text can be compared
        let seen = hide(
            &before
                .iter()
                .map(|l| strip(l))
                .collect::<Vec<_>>()
                .join("\n"),
        );
        if seen
            != after
                .iter()
                .map(|l| strip(l))
                .collect::<Vec<_>>()
                .join("\n")
        {
            after = seen.split('\n').map(str::to_owned).collect();
        }
        before = after.clone();
    }
    let passes: [(&Pattern, Read); 2] = [(&NOISE_RE, strip), (&MOVES_RE, render)];
    for (noise, read) in passes {
        after = hide_reading(&before, &after, noise, read, hide);
        if before.len() != after.len() {
            before = after.clone();
        }
    }
    after.join("\n")
}

fn has_noise(text: &str) -> bool {
    if !text.is_ascii() {
        return NOISE_RE.search(text).is_some();
    }
    text.bytes()
        .any(|c| (c < 0x20 || c == 0x7f) && !matches!(c, b'\t' | b'\n' | b'\r'))
        || (text.contains('\r') && NOISE_RE.search(text).is_some())
}

/// `strip_ansi` for text that is hidden afterwards. Text with cursor moves is hidden once before
/// too: without them nobody can tell which characters were typed over.
pub fn strip_codes(text: &str, hide: &dyn Fn(&str) -> String) -> String {
    if CURSOR_RE.search(text).is_some() {
        strip_ansi(&hide(text)).into_owned()
    } else {
        strip_ansi(text).into_owned()
    }
}

/// `after`, the lines of `before` with their secrets hidden, without those only `read` shows.
fn hide_reading(
    before: &[String],
    after: &[String],
    noise: &Pattern,
    read: Read,
    hide: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let noisy: Vec<usize> = before
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            noise
                .search(line.strip_suffix('\r').unwrap_or(line))
                .is_some()
        })
        .map(|(i, _)| i)
        .collect();
    if noisy.is_empty() {
        return after.to_vec();
    }
    let mut plain = before.to_vec();
    let mut masked = after.to_vec();
    for &i in &noisy {
        plain[i] = read(&before[i]);
        masked[i] = if after[i] == before[i] {
            plain[i].clone()
        } else {
            read(&after[i])
        };
    }
    let same = masked == plain;
    if nothing_near(&plain, &noisy, hide) && (same || nothing_near(&masked, &noisy, hide)) {
        return after.to_vec();
    }
    let split = |s: String| s.split('\n').map(str::to_owned).collect::<Vec<_>>();
    let seen = split(hide(&plain.join("\n")));
    if same && seen == plain {
        return after.to_vec();
    }
    let hidden = if same {
        seen.clone()
    } else {
        split(hide(&masked.join("\n")))
    };
    for (start, end) in [(&plain, &seen), (&masked, &hidden)] {
        if end.len() != after.len() {
            return swap_middle(after, start, end); // a key block became one line
        }
    }
    let mut result = after.to_vec();
    for (i, line) in masked.iter().enumerate() {
        // Hiding made the line shorter: its cursor moves would now join other characters than before.
        let shifted = after[i] != before[i] && CURSOR_RE.search(&after[i]).is_some();
        if seen[i] == plain[i] || (seen[i] == *line && !shifted) {
            continue; // nothing to hide, or already hidden: the line keeps its codes
        }
        let joined = join_readings(line, &seen[i], &hidden[i], &plain[i]);
        if joined != *line || shifted {
            result[i] = joined;
        }
    }
    result
}

/// A cheap look: does `hide` leave the `noisy` lines and their neighbours as they are?
fn nothing_near(lines: &[String], noisy: &[usize], hide: &dyn Fn(&str) -> String) -> bool {
    if lines.iter().map(|l| l.chars().count()).sum::<usize>() < ALWAYS_WHOLE_CHARS
        || noisy.iter().any(|&i| {
            ORDERED_KEY_BLOCK_CUES
                .iter()
                .any(|cue| lines[i].contains(cue))
        })
    {
        return false; // the lines of a key block, or of an unclosed quote, depend on each other
    }
    let around: std::collections::BTreeSet<usize> = noisy
        .iter()
        .flat_map(|&i| [i.wrapping_sub(1), i, i + 1])
        .filter(|&k| k < lines.len())
        .collect();
    let mut near: Vec<&str> = Vec::new();
    let mut last: Option<usize> = None;
    for i in around {
        if Some(i) != last.map(|l| l + 1) && !(last.is_none() && i == 0) {
            near.extend(["", ""]);
        }
        near.push(&lines[i]);
        last = Some(i);
    }
    let text = near.join("\n");
    hide(&text) == text
}

fn common_prefix_len<T: PartialEq>(
    a: impl Iterator<Item = T>,
    b: impl Iterator<Item = T>,
) -> usize {
    a.zip(b).take_while(|(x, y)| x == y).count()
}

fn py_split(text: &str) -> std::collections::HashSet<&str> {
    text.split(crate::utils::text::whitespace)
        .filter(|w| !w.is_empty())
        .collect()
}

/// One line from three: `line` as hidden with its codes, `seen` as hidden after they were
/// removed from `plain`, and `hidden`, both one after the other. The codes can also have shown a
/// secret that `seen` does not hide.
fn join_readings(line: &str, seen: &str, hidden: &str, plain: &str) -> String {
    let seen_chars: Vec<char> = seen.chars().collect();
    let hidden_chars: Vec<char> = hidden.chars().collect();
    let head = common_prefix_len(seen_chars.iter(), hidden_chars.iter());
    let tail = common_prefix_len(
        seen_chars[head..].iter().rev(),
        hidden_chars[head..].iter().rev(),
    );
    let shown: String = seen_chars[..head].iter().collect();
    let rest: String = seen_chars[seen_chars.len() - tail..].iter().collect();
    if format!("{shown}***{rest}") == line {
        return line.to_owned();
    }
    let line_words = py_split(line);
    let plain_only: std::collections::HashSet<&str> =
        py_split(plain).difference(&line_words).copied().collect();
    if py_split(seen).is_disjoint(&plain_only) {
        return seen.to_owned();
    }
    let last_word = shown.rsplit(' ').next().unwrap_or_default();
    format!("{}***", &shown[..shown.len() - last_word.len()])
}

/// `lines` with the part that changed between `read` and `hidden` taken from `hidden`.
fn swap_middle(lines: &[String], read: &[String], hidden: &[String]) -> Vec<String> {
    let head = common_prefix_len(read.iter(), hidden.iter());
    let tail = common_prefix_len(read[head..].iter().rev(), hidden[head..].iter().rev());
    let mut out = lines[..head.min(lines.len())].to_vec();
    out.extend_from_slice(&hidden[head..hidden.len() - tail]);
    out.extend_from_slice(&lines[lines.len().saturating_sub(tail)..]);
    out
}

fn strip(line: &str) -> String {
    // Each pass ends at the last terminator, so an opening without an end cannot scan the line
    // again and again.
    let end = [
        line.rfind('\x07').map(|i| i + 1),
        line.rfind("\x1b\\").map(|i| i + 2),
        line.rfind('\u{9c}').map(|i| i + '\u{9c}'.len_utf8()),
    ]
    .into_iter()
    .flatten()
    .max()
    .unwrap_or(0);
    let line = format!("{}{}", OSC_RE.sub_literal(&line[..end], ""), &line[end..]);
    let end = line.rfind("\x1b\\").map_or(0, |i| i + 2);
    let line = format!(
        "{}{}",
        STRING_RE.sub_literal(&line[..end], ""),
        &line[end..]
    );
    INVISIBLE_RE
        .sub_literal(&ESCAPE_RE.sub_literal(&line, ""), "")
        .into_owned()
}

/// The line as a terminal shows it after its cursor moves.
fn render(line: &str) -> String {
    let mut cells: Vec<char> = Vec::new();
    let mut at: usize = 0;
    let mut work: isize = 20 * line.chars().count() as isize + 100_000;
    for step in STEP_RE.finditer(&keep_moves(line)) {
        let (count, mv, control, text) =
            (step.group(1), step.group(2), step.group(3), step.group(4));
        let n = match count {
            Some(c) if !c.is_empty() => {
                let digits: String = c.chars().take(6).collect();
                digits.parse::<usize>().unwrap_or(0).min(MAX_COLUMN)
            }
            _ => 1,
        };
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            if at > cells.len() {
                cells.resize(at, ' ');
            }
            let chars: Vec<char> = text.chars().collect();
            let end = (at + chars.len()).min(cells.len());
            let len = chars.len();
            cells.splice(at..end, chars);
            at += len;
        } else if let Some(control) = control {
            at = if control == "\r" {
                0
            } else {
                at.saturating_sub(1)
            };
        } else if matches!(mv, Some("C" | "a")) {
            at = at.max((at + n).min(cells.len().max(MAX_COLUMN)));
        } else if mv == Some("D") {
            at = at.saturating_sub(n);
        } else if matches!(mv, Some("G" | "`")) {
            at = n.saturating_sub(1);
        } else if work < 0 {
            return strip(line); // built to be slow, not to be read
        } else if mv == Some("P") {
            work -= cells.len() as isize - at as isize;
            if at < cells.len() {
                let end = (at + n).min(cells.len());
                cells.drain(at..end);
            }
        } else if mv == Some("X") {
            if at < cells.len() {
                let end = (at + n).min(cells.len());
                cells[at..end].fill(' ');
            }
        } else if mv == Some("K") {
            if matches!(count, Some("" | "0") | None) {
                cells.truncate(at);
            } else {
                let end = if count == Some("2") {
                    cells.len()
                } else {
                    (at + 1).min(cells.len())
                };
                work -= end as isize;
                cells[..end].fill(' ');
            }
        }
    }
    cells.into_iter().collect()
}

/// `line` with only its text and its cursor moves.
fn keep_moves(line: &str) -> String {
    let mut kept = String::new();
    let mut last = 0;
    for mv in MOVES_RE.finditer(line) {
        kept.push_str(&strip(&line[last..mv.start()]));
        kept.push_str(mv.all());
        last = mv.end();
    }
    kept.push_str(&strip(&line[last..]));
    kept
}

#[cfg(test)]
mod upstream_as_read_tests {
    use super::*;

    fn hide(text: &str) -> String {
        text.replace("sk-abcdef", "***")
    }

    #[test]
    fn codes_inside_a_key_are_read_through() {
        assert_eq!(as_read("plain sk-abcdef", &hide), "plain ***");
        assert_eq!(
            as_read("key sk-abc\x1b[31mdef\nnext", &hide),
            "key ***\nnext"
        );
        assert_eq!(as_read("key sk-abc\u{200b}def", &hide), "key ***");
        // Cursor moves: what shows after the overwrite is what is read.
        assert_eq!(as_read("sk-abcxyz\x1b[3Ddef", &hide), "***");
        assert_eq!(
            as_read("colour \x1b[32mok\x1b[0m", &hide),
            "colour \x1b[32mok\x1b[0m"
        );
        assert_eq!(render("abc\rX\x1b[1CZ"), "XbZ");
        assert_eq!(render("abcdef\x1b[3D\x1b[K"), "abc");
        assert_eq!(strip("a\x1b]0;title\x07b\x1b[1mc\u{200b}"), "abc");
        assert_eq!(strip_codes("a\x1b[31mb", &hide), "ab");
    }
}
