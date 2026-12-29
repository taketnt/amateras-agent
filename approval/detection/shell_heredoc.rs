//! Conservative here-document boundaries. Uncertain delimiters never authorize masking.
use super::parser_budget::{next, parser_budget, scan_shell, Inconclusive, Kind, Scan};
use std::ops::Range;

#[derive(Debug, Clone)]
pub struct Heredoc {
    pub owner: Range<usize>,
    pub body: Range<usize>,
    pub quoted: bool,
    pub close_end: usize,
    consumer: Consumer,
}
#[derive(Clone, Copy, Debug)]
enum Consumer {
    Data,
    Code,
    Unknown,
}
struct Spec {
    delimiter: String,
    quoted: bool,
    tabs: bool,
    after: usize,
}
fn operator(s: &str, i: usize) -> Scan<Spec> {
    let mut pos = i + 2;
    let tabs = s[pos..].starts_with('-');
    if tabs {
        pos += 1;
    }
    while s[pos..].starts_with([' ', '\t']) {
        pos += 1;
    }
    let mut delimiter = String::new();
    let mut quoted = false;
    let mut quote = None;
    while pos < s.len() {
        let c = next(s, pos)?;
        if quote.is_none() && (c.is_whitespace() || ";&|<>()".contains(c)) {
            break;
        }
        pos += c.len_utf8();
        if matches!(c, '\n' | '\r' | '\0') {
            return Err(Inconclusive::Unterminated);
        }
        if quote == Some(c) {
            quote = None;
            continue;
        }
        if quote.is_none() && matches!(c, '\'' | '"') {
            quoted = true;
            quote = Some(c);
            continue;
        }
        if quote.is_none() && matches!(c, '$' | '\x60' | '#') {
            return Err(Inconclusive::Unsupported);
        }
        if c == '\\' && quote != Some('\'') {
            quoted = true;
            let escaped = next(s, pos)?;
            if matches!(escaped, '\n' | '\r') {
                return Err(Inconclusive::Unsupported);
            }
            if quote == Some('"') && !"$\x60\"\\".contains(escaped) {
                delimiter.push('\\');
            }
            delimiter.push(escaped);
            pos += escaped.len_utf8();
        } else {
            delimiter.push(c);
        }
    }
    if quote.is_some() || (!quoted && delimiter.is_empty()) {
        return Err(Inconclusive::Unterminated);
    }
    Ok(Spec {
        delimiter,
        quoted,
        tabs,
        after: pos,
    })
}
fn find_end(s: &str, mut cursor: usize, spec: &Spec) -> Scan<(usize, usize)> {
    let mut start = cursor;
    let mut line = String::new();
    while cursor < s.len() {
        let end = s[cursor..].find('\n').map_or(s.len(), |j| cursor + j);
        line.push_str(&s[cursor..end]);
        cursor = end + usize::from(end < s.len());
        if !spec.quoted
            && end < s.len()
            && line.bytes().rev().take_while(|&c| c == b'\\').count() % 2 == 1
        {
            line.pop();
            continue;
        }
        let candidate = if spec.tabs {
            line.trim_start_matches('\t')
        } else {
            line.as_str()
        };
        if candidate == spec.delimiter {
            return Ok((start, cursor));
        }
        start = cursor;
        line.clear();
    }
    Err(Inconclusive::Unterminated)
}
fn consumer(header: &str) -> Consumer {
    if header.chars().any(|c| ";&|(){}$\x60\\#".contains(c)) {
        return Consumer::Unknown;
    }
    let mut words = header.split_whitespace();
    let mut first = words.next().unwrap_or("");
    if first == "env" {
        first = words.next().unwrap_or("");
    }
    let name = first
        .split('<')
        .next()
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("");
    match name {
        "cat" => Consumer::Data,
        "python" | "python3" | "osascript" => Consumer::Code,
        _ if name
            .strip_prefix("python3.")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())) =>
        {
            Consumer::Code
        }
        _ => Consumer::Unknown,
    }
}
pub fn iter_heredoc_bodies(command: &str) -> Scan<Vec<Heredoc>> {
    if !command.contains("<<") {
        return Ok(Vec::new());
    }
    let mut budget = parser_budget(command);
    let mut cursor = 0;
    let mut bodies = Vec::new();
    while cursor < command.len() {
        let mut specs = Vec::new();
        let mut end = command.len();
        let mut skip = cursor;
        scan_shell(command, cursor, &mut budget, |e| {
            if e.start < skip || e.quote.is_some() || e.kind != Kind::Char {
                return Ok(true);
            }
            let rest = &command[e.start..];
            if rest.starts_with("<<<") {
                skip = e.start + 3;
            } else if rest.starts_with("<<") {
                if e.depth > 0 {
                    return Err(Inconclusive::Unsupported);
                }
                let spec = operator(command, e.start)?;
                skip = spec.after;
                specs.push(spec);
            } else if e.depth == 0 && rest.starts_with('\n') {
                end = e.start;
                return Ok(false);
            }
            Ok(true)
        })?;
        let owner = cursor..end;
        cursor = end + usize::from(end < command.len());
        let consumer = if specs.iter().all(|s| s.quoted) {
            consumer(&command[owner.clone()])
        } else {
            Consumer::Unknown
        };
        for spec in specs {
            let (close, after) = find_end(command, cursor, &spec)?;
            budget.charge(after - cursor)?;
            bodies.push(Heredoc {
                owner: owner.clone(),
                body: cursor..close,
                quoted: spec.quoted,
                close_end: after,
                consumer,
            });
            cursor = after;
        }
    }
    Ok(bodies)
}
pub fn heredoc_body_spans(command: &str) -> Scan<Vec<Range<usize>>> {
    Ok(iter_heredoc_bodies(command)?
        .into_iter()
        .map(|d| d.body)
        .collect())
}
fn replace(command: &str, code: bool, keep_newlines: bool) -> Scan<String> {
    let mut out = String::new();
    let mut cursor = 0;
    for doc in iter_heredoc_bodies(command)? {
        if !doc.quoted
            || !(matches!(doc.consumer, Consumer::Data)
                || code && matches!(doc.consumer, Consumer::Code))
        {
            continue;
        }
        out.push_str(&command[cursor..doc.body.start]);
        cursor = if keep_newlines {
            doc.close_end
        } else {
            doc.body.end
        };
        if keep_newlines {
            out.extend(
                command[doc.body.start..cursor]
                    .chars()
                    .filter(|&c| c == '\n'),
            );
        }
    }
    out.push_str(&command[cursor..]);
    Ok(out)
}
pub fn strip_inert_heredoc_bodies(command: &str, mask_code_consumers: bool) -> Scan<String> {
    replace(command, mask_code_consumers, true)
}
pub fn mask_heredoc_bodies_for_shell_scan(command: &str, code_consumers: bool) -> Scan<String> {
    replace(command, code_consumers, false)
}
