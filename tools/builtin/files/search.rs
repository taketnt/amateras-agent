use super::{binary::has_binary_extension, models::SearchResult, native::Workspace};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Instant, SystemTime},
};
pub struct SearchRequest<'a> {
    pub pattern: &'a str,
    pub path: &'a str,
    pub target: &'a str,
    pub file_glob: Option<&'a str>,
    pub output_mode: &'a str,
    pub context: usize,
    pub modified: bool,
    pub offset: usize,
    pub limit: usize,
    pub hidden: bool,
}
pub fn glob(pattern: &str, value: &str) -> bool {
    let (mut p, mut s) = (pattern, value);
    let mut retry = None;
    while !s.is_empty() {
        if let Some(rest) = p.strip_prefix('*') {
            p = rest;
            retry = Some((rest, s));
            continue;
        }
        let n = s.chars().next().unwrap().len_utf8();
        if p.starts_with('?') {
            p = &p[1..];
            s = &s[n..];
        } else if p.starts_with(&s[..n]) {
            p = &p[n..];
            s = &s[n..];
        } else if let Some((rest, tail)) = retry {
            let Some(c) = tail.chars().next() else {
                return false;
            };
            p = rest;
            s = &tail[c.len_utf8()..];
            retry = Some((rest, s));
        } else {
            return false;
        }
    }
    p.trim_matches('*').is_empty()
}
fn preview(line: &str, needle: &str) -> String {
    if line.chars().take(501).count() <= 500 {
        return line.to_owned();
    }
    let at = line.find(needle).unwrap_or(0);
    let begin = line[..at].char_indices().rev().nth(249).map_or(0, |v| v.0);
    let excerpt: String = line[begin..].chars().take(500).collect();
    format!(
        "{}{}{}",
        if begin == 0 { "" } else { "…" },
        excerpt,
        if begin + excerpt.len() == line.len() {
            ""
        } else {
            "…"
        }
    )
}
pub type Matcher<'a> = dyn Fn(&str, &str) -> bool + 'a;
pub(super) fn search(
    workspace: &Workspace,
    q: &SearchRequest<'_>,
    allows: &dyn Fn(&str) -> bool,
    matcher: Option<&Matcher<'_>>,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<SearchResult, &'static str> {
    if !matches!(q.target, "files" | "content")
        || !matches!(q.output_mode, "files_only" | "count" | "content")
        || q.pattern.len() > 4096
        || q.file_glob.is_some_and(|s| s.len() > 4096)
    {
        return Err("invalid search options");
    }
    let root = if q.path == "." { "" } else { q.path };
    let mut paths = vec![];
    let mut stack = vec![root.to_owned()];
    let mut result = SearchResult::default();
    let expired = || Instant::now() >= deadline || cancel.load(Ordering::Acquire);
    let mut scanned = 0usize;
    let mut skipped = 0usize;
    if !root.is_empty() && !allows(root) {
        return Err("search path denied");
    }
    'walk: while let Some(dir) = stack.pop() {
        if expired() {
            return Err("search cancelled or timed out");
        }
        let entries = match workspace.entries(&dir) {
            Ok(v) => v,
            Err(_)
                if dir == root
                    && !root.is_empty()
                    && workspace.probe(root, false).ok().flatten().is_some() =>
            {
                paths.push((root.into(), SystemTime::UNIX_EPOCH));
                break;
            }
            Err(_) if dir == root => return Err("search root unavailable"),
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        for (name, meta) in entries {
            scanned += 1;
            if scanned > 100_000 {
                result.truncated = true;
                break 'walk;
            }
            if !q.hidden && name.starts_with('.') {
                continue;
            }
            let path = if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}/{name}")
            };
            if !allows(&path) {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if let Some(g) = q.file_glob {
                if !glob(g, &name) && !glob(g, &path) {
                    continue;
                }
            }
            if q.target == "files" && !glob(q.pattern, &name) && !glob(q.pattern, &path) {
                continue;
            }
            paths.push((path, meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        }
    }
    if q.modified {
        paths.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    }
    let cap = q.limit.clamp(1, 2000);
    let end = q.offset.saturating_add(cap);
    let mut bytes = 0usize;
    for (path, _) in paths {
        if expired() {
            return Err("search cancelled or timed out");
        }
        if q.target == "files" {
            if !glob(q.pattern, &path) && !glob(q.pattern, path.rsplit('/').next().unwrap_or("")) {
                continue;
            }
            if (q.offset..end).contains(&result.total_count) {
                result.files.push(path);
            }
            result.total_count += 1;
            continue;
        }
        if has_binary_extension(&path) {
            continue;
        }
        let Ok(Some(data)) = workspace.probe(&path, true) else {
            skipped += 1;
            continue;
        };
        bytes += data.len();
        if bytes > 128 * 1024 * 1024 {
            result.truncated = true;
            break;
        }
        let Ok(text) = std::str::from_utf8(&data) else {
            continue;
        };
        if text.contains('\0') {
            continue;
        }
        let mut count = 0;
        let mut context_end = 0;
        let mut previous = std::collections::VecDeque::<(usize, &str)>::new();
        for (i, line) in text.lines().enumerate() {
            if i % 256 == 0 && expired() {
                return Err("search cancelled or timed out");
            }
            let matched = matcher.map_or_else(|| line.contains(q.pattern), |m| m(q.pattern, line));
            if matched {
                count += 1;
            }
            if q.output_mode == "files_only" && matched {
                break;
            }
            if q.output_mode != "content" {
                continue;
            }
            if matched {
                for (index, prior) in previous.drain(..) {
                    if (q.offset..end).contains(&result.total_count) {
                        result
                            .matches
                            .push((path.clone(), index + 1, preview(prior, q.pattern)));
                    }
                    result.total_count += 1;
                }
                context_end = i.saturating_add(q.context.min(50)).saturating_add(1);
            }
            if i < context_end {
                if (q.offset..end).contains(&result.total_count) {
                    result
                        .matches
                        .push((path.clone(), i + 1, preview(line, q.pattern)));
                }
                result.total_count += 1;
            } else if q.context > 0 {
                previous.push_back((i, line));
                if previous.len() > q.context.min(50) {
                    previous.pop_front();
                }
            }
        }
        if count > 0 && q.output_mode != "content" {
            if (q.offset..end).contains(&result.total_count) {
                if q.output_mode == "count" {
                    result.counts.insert(path, count);
                } else {
                    result.files.push(path);
                }
            }
            result.total_count += 1;
        }
    }
    if skipped > 0 {
        result.warning = Some(format!("Skipped {skipped} unreadable paths."));
    }
    result.truncated |= result.total_count > end;
    Ok(result)
}
