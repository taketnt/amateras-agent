//! Bounded static projection of shell words, launchers and carried commands.
//! Ambiguous syntax has no successful parse. No expansion, lookup or evaluation.
use super::pipe_launchers::{launcher_chain, shell};
use std::collections::HashSet;
const MAX_INPUT: usize = 65536;
const MAX_DEPTH: usize = 3;
const MAX_SEGMENTS: usize = 256;
const MAX_WORDS: usize = 4096;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Incomplete;
#[derive(Debug, Clone)]
pub struct Segment {
    pub words: Vec<String>,
    pub chain: Vec<usize>,
    pub piped: bool,
    pub depth: usize,
}
pub fn base(word: &str) -> String {
    let name = word
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}
impl Segment {
    pub fn program(&self) -> String {
        self.chain
            .last()
            .map(|n| base(&self.words[*n]))
            .unwrap_or_default()
    }
    pub fn args(&self) -> &[String] {
        self.chain.last().map_or(&[][..], |n| &self.words[n + 1..])
    }
}
fn word_end(
    words: &mut Vec<String>,
    buf: &mut String,
    started: &mut bool,
) -> Result<(), Incomplete> {
    if *started {
        if words.len() >= MAX_WORDS {
            return Err(Incomplete);
        }
        words.push(std::mem::take(buf));
        *started = false;
    }
    Ok(())
}
fn lex(text: &str, depth: usize) -> Result<Vec<Segment>, Incomplete> {
    if text.trim().is_empty()
        || text.len() > MAX_INPUT
        || text.contains(['\0', '\u{85}', '\u{2028}', '\u{2029}'])
    {
        return Err(Incomplete);
    }
    let text = text.replace("\\\r\n", "").replace("\\\n", "");
    let mut chars = text.chars().peekable();
    let (mut quote, mut buf, mut words, mut list) = (None, String::new(), Vec::new(), Vec::new());
    let (mut started, mut piped, mut needs_rhs) = (false, false, false);
    let mut total = 0;
    while let Some(c) = chars.next() {
        if quote == Some('\'') {
            if c == '\'' {
                quote = None
            } else {
                buf.push(c)
            }
            continue;
        }
        if c == '\\' {
            let next = chars.next().ok_or(Incomplete)?;
            let drive = buf.as_bytes().get(1) == Some(&b':') || buf.starts_with("\\\\");
            if drive || (quote == Some('"') && !matches!(next, '"' | '\\' | '$' | '\x60')) {
                buf.push('\\')
            }
            started = true;
            buf.push(next);
            continue;
        }
        if matches!(c, '\x60' | '$') {
            return Err(Incomplete);
        }
        if quote == Some('"') {
            if c == '"' {
                quote = None
            } else {
                buf.push(c)
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                started = true;
                quote = Some(c);
            }
            '#' if !started => {
                while chars.peek().is_some_and(|c| *c != '\n') {
                    chars.next();
                }
            }
            ' ' | '\t' => word_end(&mut words, &mut buf, &mut started)?,
            '\n' | '\r' | ';' | '&' | '|' => {
                word_end(&mut words, &mut buf, &mut started)?;
                if !words.is_empty() {
                    total += words.len();
                    if list.len() >= MAX_SEGMENTS || total > MAX_WORDS {
                        return Err(Incomplete);
                    }
                    let chain = launcher_chain(&words)?;
                    list.push(Segment {
                        words: std::mem::take(&mut words),
                        chain,
                        piped,
                        depth,
                    });
                    needs_rhs = false;
                    piped = false;
                } else if matches!(c, '|' | '&') {
                    return Err(Incomplete);
                }
                if matches!(c, '|' | '&') {
                    let double = chars.peek() == Some(&c);
                    if double {
                        chars.next();
                    }
                    piped = c == '|' && !double;
                    needs_rhs = double || piped;
                }
            }
            '<' | '>' => {
                if started && !buf.is_empty() && buf.bytes().all(|b| b.is_ascii_digit()) {
                    buf.clear();
                    started = false;
                }
                word_end(&mut words, &mut buf, &mut started)?;
                let mut op = c.to_string();
                if chars.peek() == Some(&c) {
                    if c == '<' {
                        return Err(Incomplete);
                    }
                    chars.next();
                    op.push(c);
                }
                if chars
                    .peek()
                    .is_some_and(|v| matches!(*v, '&' | '|' | '<' | '>' | '('))
                {
                    return Err(Incomplete);
                }
                words.push(op);
            }
            '(' | ')' | '{' | '}' | '^' => return Err(Incomplete),
            _ if c.is_control() => return Err(Incomplete),
            _ => {
                started = true;
                buf.push(c);
            }
        }
    }
    if quote.is_some() {
        return Err(Incomplete);
    }
    word_end(&mut words, &mut buf, &mut started)?;
    if !words.is_empty() {
        if total + words.len() > MAX_WORDS || list.len() >= MAX_SEGMENTS {
            return Err(Incomplete);
        }
        let chain = launcher_chain(&words)?;
        list.push(Segment {
            words,
            chain,
            piped,
            depth,
        });
    } else if needs_rhs {
        return Err(Incomplete);
    }
    if list.is_empty()
        || list.iter().any(|s| {
            s.words
                .last()
                .is_some_and(|w| matches!(w.as_str(), ">" | ">>" | "<"))
        })
    {
        return Err(Incomplete);
    }
    Ok(list)
}
fn payload(s: &Segment) -> Result<Option<String>, Incomplete> {
    let name = s.program();
    let args = s.args();
    if name == "eval" || name == "call" {
        return Ok(Some(args.join(" ")));
    }
    let windows = matches!(name.as_str(), "pwsh" | "powershell" | "cmd");
    if name == "start" || name == "wsl" {
        return Ok(Some(
            args.iter()
                .skip_while(|w| w.is_empty() || w.starts_with('/'))
                .cloned()
                .collect::<Vec<_>>()
                .join(" "),
        ));
    }
    if !(shell(&name) || matches!(name.as_str(), "su" | "runuser" | "flock" | "env" | "watch")) {
        return Ok(None);
    }
    for (i, flag) in args.iter().enumerate() {
        if flag == "--" {
            break;
        }
        let lower = flag.to_ascii_lowercase();
        if windows && (lower.starts_with("-enc") || lower == "-e" || lower == "-ec") {
            return Err(Incomplete);
        }
        if name == "env" {
            if let Some(text) = flag
                .strip_prefix("--split-string=")
                .or_else(|| flag.strip_prefix("-S").filter(|s| !s.is_empty()))
            {
                return Ok(Some(text.to_owned()));
            }
            if matches!(flag.as_str(), "-S" | "--split-string") {
                return Ok(Some(args.get(i + 1..).ok_or(Incomplete)?.join(" ")));
            }
            continue;
        }
        if let Some(text) = flag.strip_prefix("--command=") {
            return Ok(Some(text.to_owned()));
        }
        if matches!(
            lower.as_str(),
            "-c" | "/c" | "/k" | "-command" | "--command" | "--session-command"
        ) || (!windows
            && flag.starts_with('-')
            && !flag.starts_with("--")
            && flag.ends_with('c'))
        {
            let rest = args
                .get(i + 1..)
                .filter(|v| !v.is_empty())
                .ok_or(Incomplete)?;
            return Ok(Some(if windows {
                rest.join(" ")
            } else {
                rest[0].clone()
            }));
        }
        if !windows && flag.starts_with('-') && !flag.starts_with("--") && flag.contains('c') {
            return Err(Incomplete);
        }
        if windows && !flag.starts_with(['-', '/']) && args.len() == 1 {
            return Ok(Some(flag.clone()));
        }
    }
    Ok(None)
}
fn scan(
    text: &str,
    depth: usize,
    remaining: &mut usize,
    out: &mut Vec<Segment>,
    seen: &mut HashSet<String>,
) -> Result<(), Incomplete> {
    if depth > MAX_DEPTH || text.len() > *remaining {
        return Err(Incomplete);
    }
    *remaining -= text.len();
    for s in lex(text, depth)? {
        if out.len() >= MAX_SEGMENTS {
            return Err(Incomplete);
        }
        let nested = payload(&s)?;
        out.push(s);
        if let Some(n) = nested {
            if seen.insert(n.clone()) {
                scan(&n, depth + 1, remaining, out, seen)?;
            }
        }
    }
    Ok(())
}
pub fn segments(command: &str) -> Result<Vec<Segment>, Incomplete> {
    let mut out = vec![];
    let mut remaining = MAX_INPUT * 2;
    scan(command, 0, &mut remaining, &mut out, &mut HashSet::new())?;
    Ok(out)
}
pub fn strip_wrapper_prefixes(command: &str) -> Result<Vec<Vec<String>>, Incomplete> {
    Ok(segments(command)?
        .into_iter()
        .filter_map(|s| s.chain.last().map(|&i| s.words[i..].to_vec()))
        .collect())
}
pub fn carried_command_variants(command: &str) -> Result<Vec<Vec<String>>, Incomplete> {
    Ok(segments(command)?
        .into_iter()
        .filter(|s| s.depth > 0)
        .map(|s| s.words)
        .collect())
}
pub fn hardline_detection_variants(command: &str) -> Result<Vec<String>, Incomplete> {
    if command.len() > MAX_INPUT {
        return Err(Incomplete);
    }
    let mut variants = vec![command.to_owned()];
    for words in strip_wrapper_prefixes(command)? {
        let text = words.join(" ");
        if !variants.contains(&text) {
            variants.push(text)
        }
    }
    Ok(variants)
}
pub fn requires_review(command: &str) -> bool {
    segments(command).is_err()
}

pub fn matches_su_value_long(value: &str) -> bool {
    matches!(
        value,
        "--shell" | "--group" | "--supp-group" | "--whitelist-environment" | "--user"
    )
}

pub fn matches_wrapper_words(value: &str) -> bool {
    matches!(
        value,
        "sudo"
            | "doas"
            | "env"
            | "exec"
            | "nohup"
            | "setsid"
            | "time"
            | "command"
            | "builtin"
            | "nice"
            | "ionice"
            | "stdbuf"
            | "timeout"
            | "xargs"
            | "prlimit"
            | "flock"
            | "unbuffer"
            | "screen"
    )
}

pub fn matches_literal_heredoc_readers(value: &str) -> bool {
    matches!(value, "cat" | "tee")
}

pub fn matches_multi_call_words(value: &str) -> bool {
    matches!(value, "busybox" | "toybox")
}

pub const MAX_CARRIER_DEPTH: usize = 3;
pub const MAX_RM_OPERANDS: usize = 64;
pub const MAX_HEADER_CONTINUATIONS: usize = 8;
