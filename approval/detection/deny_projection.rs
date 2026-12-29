//! Static inspection only. Unsupported syntax must be routed to interactive approval.
use std::collections::HashSet;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ApprovalRequired(pub &'static str);
pub type Checked<T> = Result<T, ApprovalRequired>;
pub const UNKNOWN: ApprovalRequired = ApprovalRequired("cannot determine command effects");
pub const MAX_NESTING: usize = 8;
pub const MAX_BYTES: usize = 131072;
#[derive(Debug, Clone)]
pub(crate) struct Word {
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub quoted: bool,
}
pub(crate) fn basename(s: &str) -> &str {
    let name = s.rsplit(['/', '\\']).next().unwrap_or(s);
    name.strip_suffix(".exe").unwrap_or(name)
}
pub(crate) fn assignment(s: &str) -> bool {
    s.split_once('=').is_some_and(|(key, _)| {
        !key.is_empty()
            && key
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
    })
}
pub(crate) fn scan(s: &str) -> Checked<Vec<Vec<Word>>> {
    if s.len() > MAX_BYTES || s.contains(['\0', '\r']) {
        return Err(UNKNOWN);
    }
    let mut out = Vec::new();
    let mut line = Vec::new();
    let mut chars = s.char_indices().peekable();
    while let Some(&(start, ch)) = chars.peek() {
        if matches!(ch, ';' | '&' | '|' | '\n') {
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            chars.next();
            continue;
        }
        if matches!(ch, ' ' | '\t' | '\r') {
            chars.next();
            continue;
        }
        if ch == '#' {
            for (_, v) in chars.by_ref() {
                if v == '\n' {
                    break;
                }
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            continue;
        }
        let mut quote = None;
        let mut quoted = false;
        let mut text = String::new();
        while let Some(&(_, v)) = chars.peek() {
            if quote.is_none() && matches!(v, ';' | '&' | '|' | '\n' | ' ' | '\t' | '\r') {
                break;
            }
            chars.next();
            if quote == Some(v) {
                quote = None;
                continue;
            }
            if quote.is_none() && matches!(v, '\'' | '"') {
                quote = Some(v);
                quoted = true;
                continue;
            }
            if quote != Some('\'') {
                if v == '\\' {
                    let (_, next) = chars.next().ok_or(UNKNOWN)?;
                    if next == '\n' {
                        continue;
                    }
                    if quote.is_some() && !matches!(next, '$' | '\x60' | '"' | '\\') {
                        text.push('\\')
                    }
                    text.push(next);
                    continue;
                }
                if v == '\x60'
                    || v == '$'
                    || (quote.is_none() && matches!(v, '<' | '>' | '(' | ')' | '{' | '}'))
                {
                    return Err(UNKNOWN);
                }
            }
            text.push(v)
        }
        if quote.is_some() || line.len() >= 4096 {
            return Err(UNKNOWN);
        }
        let end = chars.peek().map_or(s.len(), |v| v.0);
        if !text.is_empty() || quoted {
            line.push(Word {
                text,
                start,
                end,
                quoted,
            })
        }
    }
    if !line.is_empty() {
        out.push(line)
    }
    Ok(out)
}
pub(crate) fn executable(words: &[Word]) -> Checked<Option<usize>> {
    let mut i = 0;
    while let Some(w) = words.get(i) {
        if assignment(&w.text)
            || matches!(
                w.text.as_str(),
                "!" | "then" | "if" | "elif" | "else" | "while" | "until" | "do"
            )
        {
            i += 1;
            continue;
        }
        let tool = basename(&w.text);
        let wrapper = i;
        if tool.is_empty() || tool.contains(['*', '?', '[', '$', '%', '~']) {
            return Err(UNKNOWN);
        }
        if matches!(
            tool,
            "case" | "for" | "select" | "function" | "coproc" | "repeat" | "trap" | "alias"
        ) {
            return Err(UNKNOWN);
        }
        if !matches!(
            tool,
            "sudo" | "env" | "command" | "builtin" | "nohup" | "setsid" | "exec" | "nice" | "time"
        ) {
            return Ok(Some(i));
        }
        i += 1;
        while let Some(opt) = words
            .get(i)
            .map(|w| w.text.as_str())
            .filter(|s| s.starts_with('-'))
        {
            if tool == "env" && (opt.starts_with("-S") || opt.starts_with("--split-string")) {
                if wrapper + 1 != i {
                    return Err(UNKNOWN);
                }
                return Ok(Some(wrapper));
            }
            if opt == "--" {
                i += 1;
                break;
            }
            let value = match tool {
                "sudo" => matches!(
                    opt,
                    "-C" | "--chdir"
                        | "-c"
                        | "--close-from"
                        | "-g"
                        | "--group"
                        | "-h"
                        | "--host"
                        | "-p"
                        | "--prompt"
                        | "-R"
                        | "--chroot"
                        | "-T"
                        | "--command-timeout"
                        | "-u"
                        | "--user"
                ),
                "env" => matches!(opt, "-a" | "--argv0" | "-C" | "--chdir" | "-u" | "--unset"),
                "nice" => matches!(opt, "-n" | "--adjustment"),
                "exec" => opt == "-a",
                "time" => matches!(opt, "-f" | "--format" | "-o" | "--output"),
                _ => false,
            };
            if !value
                && !matches!(
                    opt,
                    "-i" | "-n"
                        | "-p"
                        | "-v"
                        | "-V"
                        | "-E"
                        | "--ignore-environment"
                        | "--preserve-env"
                        | "--non-interactive"
                )
            {
                return Err(UNKNOWN);
            }
            i += if value { 2 } else { 1 };
            if i > words.len() {
                return Err(UNKNOWN);
            }
        }
    }
    Ok(None)
}
pub(crate) fn payload(tool: &str, args: &[String]) -> Checked<Option<String>> {
    let value = match tool {
        "eval" => Some(args.join(" ")),
        "bash" | "dash" | "ksh" | "sh" | "zsh" => {
            let Some(i) = args
                .iter()
                .position(|s| s.starts_with('-') && !s.starts_with("--") && s.contains('c'))
            else {
                return Err(UNKNOWN);
            };
            Some(args.get(i + 1).ok_or(UNKNOWN)?.clone())
        }
        "env" => {
            let opt = args.first().ok_or(UNKNOWN)?;
            let attached = opt
                .strip_prefix("-S")
                .or_else(|| opt.strip_prefix("--split-string="))
                .unwrap_or("");
            let content = if attached.is_empty() {
                args.get(1).ok_or(UNKNOWN)?
            } else {
                attached
            };
            let used = if attached.is_empty() { 2 } else { 1 };
            if args.len() != used || content.contains(['\\', '$']) {
                return Err(UNKNOWN);
            }
            Some(content.to_string())
        }
        "source" | "." | "xargs" | "parallel" | "cmd" | "powershell" | "pwsh" => {
            return Err(UNKNOWN)
        }
        _ => None,
    };
    Ok(value)
}
pub fn deny_projection_variants(command: &str) -> Checked<Vec<String>> {
    if command.len() > MAX_BYTES {
        return Err(UNKNOWN);
    }
    let mut budget = (MAX_NESTING + 1) * command.len() + 1024;
    let mut seen = HashSet::new();
    let mut pending = vec![(command.to_owned(), 0usize)];
    let mut variants = Vec::new();
    while let Some((s, depth)) = pending.pop() {
        if !seen.insert(s.clone()) {
            continue;
        }
        if depth > MAX_NESTING {
            return Err(UNKNOWN);
        }
        budget = budget.checked_sub(s.len()).ok_or(UNKNOWN)?;
        for words in scan(&s)? {
            let Some(i) = executable(&words)? else {
                continue;
            };
            let w = &words[i];
            let args: Vec<_> = words[i + 1..].iter().map(|w| w.text.clone()).collect();
            let bare = basename(&w.text);
            variants.push(
                words[i..]
                    .iter()
                    .map(|w| &s[w.start..w.end])
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            let raw = words[i + 1..]
                .iter()
                .map(|v| &s[v.start..v.end])
                .collect::<Vec<_>>()
                .join(" ");
            for name in [w.text.as_str(), bare] {
                for tail in [&raw, &args.join(" ")] {
                    let v = if args.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{name} {tail}")
                    };
                    variants.push(v.clone());
                    variants.push(v.to_ascii_lowercase());
                }
            }
            if let Some(inner) = payload(bare, &args)? {
                pending.push((inner, depth + 1));
            }
        }
    }
    let mut unique = HashSet::new();
    variants.retain(|s| unique.insert(s.clone()));
    Ok(variants)
}

pub fn requires_review(command: &str) -> bool {
    deny_projection_variants(command).is_err()
}
