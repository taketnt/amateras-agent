//! Project GNU env split arguments without consulting the process environment.
use super::parser_budget::{parser_budget, Inconclusive, Scan};

fn name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .enumerate()
            .all(|(i, c)| c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()))
}
#[derive(Default)]
struct Word {
    literal: String,
    raw: String,
    quoted: bool,
}
impl Word {
    fn push(&mut self, c: char) {
        self.literal.push(c);
        self.raw.push(c);
    }
    fn started(&self) -> bool {
        self.quoted || !self.raw.is_empty()
    }
}
fn split(payload: &str, unresolved: bool) -> Scan<Vec<String>> {
    if payload.contains('\0') {
        return Err(Inconclusive::Unsupported);
    }
    let mut chars = payload.chars().peekable();
    let mut quote = None;
    let mut words = Vec::new();
    let mut w = Word::default();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let escaped = *chars.peek().ok_or(Inconclusive::Unterminated)?;
            if quote == Some('\'') && !matches!(escaped, '\'' | '\\') {
                w.push(c);
                continue;
            }
            chars.next();
            if quote.is_none() && escaped == 'c' {
                break;
            }
            if quote.is_none() && escaped == '_' {
                if w.started() {
                    words.push(std::mem::take(&mut w));
                }
                continue;
            }
            w.push(match escaped {
                'f' => '\x0c',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'v' => '\x0b',
                '_' => ' ',
                '#' | '$' | '"' | '\'' | '\\' => escaped,
                _ => return Err(Inconclusive::Unsupported),
            });
        } else if matches!(c, '\'' | '"') && (quote.is_none() || quote == Some(c)) {
            quote = if quote.is_none() { Some(c) } else { None };
            w.quoted = true;
        } else if quote.is_none() && (c.is_ascii_whitespace() || c == '\x0b') {
            if w.started() {
                words.push(std::mem::take(&mut w));
            }
        } else if quote.is_none() && c == '#' && !w.started() {
            break;
        } else if c == '$' && quote != Some('\'') {
            if !unresolved || chars.next() != Some('{') {
                return Err(Inconclusive::Expansion);
            }
            let mut var = String::new();
            loop {
                match chars.next() {
                    None => return Err(Inconclusive::Unterminated),
                    Some('}') => break,
                    Some(c) => var.push(c),
                }
            }
            if !name(&var) {
                return Err(Inconclusive::Expansion);
            }
            w.raw.push('$');
            w.raw.push('{');
            w.raw.push_str(&var);
            w.raw.push('}');
        } else {
            w.push(c);
        }
    }
    if quote.is_some() {
        return Err(Inconclusive::Unterminated);
    }
    if w.started() {
        words.push(w);
    }
    if !unresolved {
        return Ok(words.into_iter().map(|w| w.raw).collect());
    }
    let mut out = Vec::new();
    for w in words {
        if out.is_empty() {
            if w.raw.split_once('=').is_some_and(|(n, _)| name(n)) {
                continue;
            }
            if !w.literal.is_empty() {
                out.push(w.literal);
                continue;
            }
            if !w.quoted {
                continue;
            }
        }
        out.push(w.raw);
    }
    Ok(out)
}
pub fn split_env_string(payload: &str) -> Scan<Vec<String>> {
    split(payload, false)
}
/// Hypothetical detection-only words. This projection is never an authorization result.
pub fn split_env_string_unresolved(payload: &str) -> Scan<Vec<String>> {
    split(payload, true)
}
fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
    {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}
pub fn env_split_payload(tokens: &[String], unresolved: bool) -> Scan<Option<String>> {
    let mut args = tokens.get(1..).unwrap_or_default().to_vec();
    let mut budget = parser_budget(&args.join(" "));
    let mut changed = false;
    for depth in 0..=8 {
        budget.charge(args.iter().map(String::len).sum())?;
        let mut i = 0;
        let mut payload = None;
        while let Some(t) = args.get(i) {
            i += 1;
            if t == "--" || !t.starts_with('-') {
                break;
            }
            if let Some(opt) = t.strip_prefix("--") {
                let (key, arg) = opt
                    .split_once('=')
                    .map_or((opt, None), |(k, v)| (k, Some(v)));
                if key == "split-string" {
                    payload = arg.or_else(|| {
                        i += 1;
                        args.get(i - 1).map(String::as_str)
                    });
                    if payload.is_none() {
                        return Err(Inconclusive::Unterminated);
                    }
                    break;
                }
                if arg.is_none() && matches!(key, "unset" | "chdir" | "argv0") {
                    i += 1;
                }
            } else {
                for (offset, c) in t.char_indices().skip(1) {
                    if matches!(c, 'S' | 'u' | 'C' | 'a') {
                        let mut value = Some(&t[offset + 1..]).filter(|v| !v.is_empty());
                        if value.is_none() {
                            value = args.get(i).map(String::as_str);
                            i += 1;
                        }
                        if value.is_none() {
                            return Err(Inconclusive::Unterminated);
                        }
                        if c == 'S' {
                            payload = value;
                        }
                        break;
                    }
                }
                if payload.is_some() {
                    break;
                }
            }
        }
        let Some(raw) = payload else { break };
        let mut rebuilt = match split_env_string(raw) {
            Err(Inconclusive::Expansion) if unresolved => split_env_string_unresolved(raw)?,
            result => result?,
        };
        rebuilt.extend_from_slice(&args[i..]);
        args = rebuilt;
        changed = true;
        if !args.first().is_some_and(|v| v.starts_with('-')) {
            break;
        }
        if depth == 8 {
            return Err(Inconclusive::Depth);
        }
    }
    Ok(changed.then(|| {
        args.iter()
            .map(|s| shell_quote(s))
            .collect::<Vec<_>>()
            .join(" ")
    }))
}
