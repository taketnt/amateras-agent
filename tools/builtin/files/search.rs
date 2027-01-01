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

use super::guards::validate_relative;
use crate::agent::search_policy::prune_directory;
use std::{
    collections::{HashSet, VecDeque},
    io,
};

const MAX_ENTRIES: usize = 100_000;
const MAX_BYTES: usize = 128 * 1024 * 1024;
const MAX_ROOTS: usize = 64;
const MAX_PROBE_BYTES: usize = 8 * 1024 * 1024;
const MAX_PROBE_FILES: usize = 512;

#[derive(Clone, Copy)]
struct Info {
    dir: bool,
    time: SystemTime,
    len: u64,
}
impl From<std::fs::Metadata> for Info {
    fn from(m: std::fs::Metadata) -> Self {
        Self {
            dir: m.is_dir(),
            time: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            len: m.len(),
        }
    }
}
trait Source {
    fn info(&self, path: &str) -> io::Result<Info>;
    fn children(&self, dir: &str) -> io::Result<Vec<(String, Info)>>;
    fn read(&self, path: &str) -> Option<Vec<u8>>;
}
impl Source for Workspace {
    fn info(&self, path: &str) -> io::Result<Info> {
        self.search_metadata(path).map(Into::into)
    }
    fn children(&self, dir: &str) -> io::Result<Vec<(String, Info)>> {
        Ok(self
            .entries(dir)?
            .into_iter()
            .map(|(name, m)| (name, m.into()))
            .collect())
    }
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.probe(path, true).ok().flatten()
    }
}

pub(super) struct SearchAccess<'a> {
    pub allows: &'a dyn Fn(&str) -> bool,
    pub matcher: Option<&'a Matcher<'a>>,
    pub deadline: Instant,
    pub cancel: &'a AtomicBool,
    pub check_hidden: bool,
}
impl SearchAccess<'_> {
    fn check(&self) -> Result<(), String> {
        if Instant::now() >= self.deadline || self.cancel.load(Ordering::Acquire) {
            return Err("search cancelled or timed out".into());
        }
        Ok(())
    }
    fn matches(&self, pattern: &str, line: &str) -> bool {
        self.matcher
            .map_or_else(|| line.contains(pattern), |m| m(pattern, line))
    }
}

type Roots = Vec<(String, Info)>;
fn resolve_roots(
    source: &impl Source,
    path: &str,
    access: &SearchAccess<'_>,
    mut authorize: impl FnMut(&str) -> Result<(), String>,
    warnings: &mut Vec<String>,
) -> Result<Roots, String> {
    let inspect = |s: &str| -> Result<Option<(String, Info)>, String> {
        access.check()?;
        if s != "." {
            validate_relative(s)?;
        }
        if !(access.allows)(s) {
            return Err("search path denied".into());
        }
        let key = if s == "." { "" } else { s };
        match source.info(key) {
            Ok(info) => Ok(Some((key.into(), info))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err("search root unavailable".into()),
        }
    };
    // A real file named "a, b" always wins. Only a definite miss enables splitting.
    if let Some(root) = inspect(path)? {
        return Ok(vec![root]);
    }
    let parts: Vec<_> = if path.contains(',') {
        path.split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect()
    } else {
        path.split_whitespace().collect()
    };
    if parts.len() < 2 {
        return Err("search root unavailable".into());
    }
    if parts.len() > MAX_ROOTS {
        return Err("too many search roots".into());
    }
    let mut roots = vec![];
    let mut missing = vec![];
    let mut seen = HashSet::new();
    for part in &parts {
        if !seen.insert(*part) {
            continue;
        }
        if *part != "." {
            validate_relative(part)?;
        }
        access.check()?;
        authorize(part)?;
        if let Some(root) = inspect(part)? {
            roots.push(root)
        } else {
            missing.push(*part)
        }
    }
    if roots.is_empty() {
        return Err("search root unavailable".into());
    }
    let mut note = format!(
        "path contained {} entries; searched {} that exist",
        parts.len(),
        roots.len()
    );
    if !missing.is_empty() {
        note.push_str(&format!(
            "; skipped missing: {}",
            missing[..missing.len().min(3)].join(", ")
        ));
        if missing.len() > 3 {
            note.push_str(&format!(" (+{} more)", missing.len() - 3))
        }
    }
    warnings.push(note);
    Ok(roots)
}

#[derive(Default)]
struct Examples {
    total: usize,
    paths: Vec<String>,
}
impl Examples {
    fn add(&mut self, path: &str) {
        self.total += 1;
        if self.paths.len() < 5 {
            self.paths.push(path.to_owned())
        }
    }
    fn describe(&self, limit: usize) -> String {
        let n = self.paths.len().min(limit);
        let mut text = self.paths[..n].join(", ");
        if self.total > n {
            text.push_str(&format!(" (+{} more)", self.total - n))
        }
        text
    }
}

#[derive(Default)]
struct Inventory {
    files: Roots,
    hidden: Roots,
    skipped: Examples,
    denied: bool,
    limited: bool,
    probe_limited: bool,
}
fn accepts(q: &SearchRequest<'_>, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let fits = |p: &str| glob(p, name) || glob(p, path);
    q.file_glob.is_none_or(fits) && (q.target != "files" || fits(q.pattern))
}
fn collect(
    source: &impl Source,
    q: &SearchRequest<'_>,
    access: &SearchAccess<'_>,
    roots: Roots,
) -> Result<Inventory, String> {
    let mut inventory = Inventory::default();
    let mut visited = HashSet::new();
    let mut scanned = 0;
    let probe = access.check_hidden && !q.hidden && q.target == "content" && q.offset == 0;
    for (root, info) in roots {
        let mut stack = vec![(root, info)];
        while let Some((dir, meta)) = stack.pop() {
            access.check()?;
            if !visited.insert(dir.clone()) {
                continue;
            }
            if !meta.dir {
                if accepts(q, &dir) {
                    inventory.files.push((dir, meta))
                }
                continue;
            }
            let entries = match source.children(&dir) {
                Ok(entries) => entries,
                Err(_) => {
                    inventory
                        .skipped
                        .add(if dir.is_empty() { "." } else { &dir });
                    continue;
                }
            };
            let probe_here = probe && !dir.split('/').any(prune_directory);
            for (name, info) in entries {
                scanned += 1;
                if scanned > MAX_ENTRIES {
                    inventory.limited = true;
                    return Ok(inventory);
                }
                if scanned % 256 == 0 {
                    access.check()?;
                }
                let hidden = !q.hidden && name.starts_with('.');
                if hidden && !probe_here {
                    continue;
                }
                let path = if dir.is_empty() {
                    name.clone()
                } else {
                    format!("{dir}/{name}")
                };
                if validate_relative(&path).is_err() || !(access.allows)(&path) {
                    if !hidden {
                        inventory.denied = true
                    } else {
                        inventory.probe_limited = true
                    }
                    continue;
                }
                if hidden {
                    if info.dir && prune_directory(&name) {
                        continue;
                    }
                    if inventory.hidden.len() < MAX_PROBE_FILES {
                        inventory.hidden.push((path, info))
                    } else {
                        inventory.probe_limited = true
                    }
                } else if info.dir {
                    stack.push((path, info))
                } else if visited.insert(path.clone()) && accepts(q, &path) {
                    inventory.files.push((path, info))
                }
            }
        }
    }
    if q.modified {
        inventory
            .files
            .sort_by(|a, b| b.1.time.cmp(&a.1.time).then(a.0.cmp(&b.0)));
    }
    Ok(inventory)
}

// A count-only diagnostic has a separate, smaller allowance. It never
// contributes rows to the primary search or displaces a visible match.
fn hidden_matches(
    source: &impl Source,
    q: &SearchRequest<'_>,
    access: &SearchAccess<'_>,
    mut stack: Roots,
    visible: &HashSet<&str>,
) -> Option<Examples> {
    let mut found = Examples::default();
    let mut remaining = MAX_PROBE_BYTES;
    let mut visited = HashSet::new();
    while let Some((path, info)) = stack.pop() {
        if !visited.insert(path.clone()) || visible.contains(path.as_str()) {
            continue;
        }
        if visited.len() > MAX_PROBE_FILES || access.check().is_err() {
            return None;
        }
        if info.dir {
            let entries = source.children(&path).ok()?;
            if entries.len() + stack.len() > MAX_PROBE_FILES {
                return None;
            }
            for (name, meta) in entries {
                if meta.dir && prune_directory(&name) {
                    continue;
                }
                let child = format!("{path}/{name}");
                if validate_relative(&child).is_err() || !(access.allows)(&child) {
                    return None;
                }
                stack.push((child, meta))
            }
        } else if accepts(q, &path) && !has_binary_extension(&path) {
            if info.len > remaining as u64 {
                return None;
            }
            let bytes = source.read(&path)?;
            remaining = remaining.checked_sub(bytes.len())?;
            if let Ok(text) = std::str::from_utf8(&bytes) {
                if text.contains('\0') {
                    continue;
                }
                for (i, line) in text.lines().enumerate() {
                    if i % 256 == 0 {
                        access.check().ok()?;
                    }
                    if access.matches(q.pattern, line) {
                        found.add(&path);
                        break;
                    }
                }
            }
        }
    }
    Some(found)
}

fn newline_pattern(pattern: &str) -> bool {
    let mut odd = false;
    for c in pattern.chars() {
        if c == '\n' || (c == 'n' && odd) {
            return true;
        }
        odd = c == '\\' && !odd;
    }
    false
}

#[derive(Default)]
struct Hints {
    casing: Examples,
    literal: Examples,
}
fn scan_lines(
    q: &SearchRequest<'_>,
    access: &SearchAccess<'_>,
    path: &str,
    text: &str,
    page: &std::ops::Range<usize>,
    result: &mut SearchResult,
    hints: &mut Hints,
) -> Result<usize, String> {
    let mut hits = 0;
    let mut context_end = 0;
    let mut prior = VecDeque::new();
    let context = q.context.min(50);
    let mut casing = false;
    let mut literal = false;
    let can_hint = result.total_count == 0 && !q.pattern.is_empty() && q.offset == 0;
    let fold = if can_hint && access.matcher.is_none() {
        Some(q.pattern.to_lowercase())
    } else {
        None
    };
    let regex = can_hint
        && access.matcher.is_some()
        && q.pattern.contains([
            '.', '[', ']', '(', ')', '{', '}', '?', '*', '+', '^', '$', '\\', '|',
        ]);
    let emit = |out: &mut SearchResult, n: usize, line: &str| {
        if page.contains(&out.total_count) {
            out.matches
                .push((path.to_owned(), n, preview(line, q.pattern)))
        }
        out.total_count += 1;
    };
    for (i, line) in text.lines().enumerate() {
        if i % 256 == 0 {
            access.check()?;
        }
        let matched = access.matches(q.pattern, line);
        if matched {
            hits += 1;
            if q.output_mode == "files_only" {
                break;
            }
        } else if hits == 0 {
            if !casing {
                casing = fold
                    .as_ref()
                    .is_some_and(|p| line.to_lowercase().contains(p));
            }
            if regex && !literal {
                literal = line.contains(q.pattern)
            }
        }
        if q.output_mode != "content" {
            continue;
        }
        if matched {
            for (n, s) in prior.drain(..) {
                emit(result, n, s)
            }
            context_end = i + context + 1;
        }
        if i < context_end {
            emit(result, i + 1, line)
        } else if context > 0 {
            prior.push_back((i + 1, line));
            if prior.len() > context {
                prior.pop_front();
            }
        }
    }
    if hits == 0 {
        if casing {
            hints.casing.add(path)
        }
        if literal {
            hints.literal.add(path)
        }
    }
    Ok(hits)
}

fn diagnose(
    q: &SearchRequest<'_>,
    result: &mut SearchResult,
    hints: Hints,
    extra: Option<Examples>,
) {
    let additional = extra.as_ref().filter(|x| x.total > 0);
    if result.total_count == 0 {
        result.warning = if newline_pattern(q.pattern) {
            Some("0 results found. Content search is line-oriented. Use context=N to inspect neighboring lines.".into())
        } else if hints.casing.total > 0 {
            Some(format!("0 exact matches, but case-insensitive matches in {} file(s): {}. Check the pattern's casing.",hints.casing.total,hints.casing.describe(5)))
        } else if let Some(x) = additional {
            Some(format!(
                "0 matches in visible files, but {} hidden file(s) match: {}.",
                x.total,
                x.describe(5)
            ))
        } else if hints.literal.total > 0 {
            Some(format!(
                "0 regex matches, but literal matches in {} file(s): {}. Check regex escaping.",
                hints.literal.total,
                hints.literal.describe(5)
            ))
        } else {
            None
        };
        if result.warning.is_some() {
            return;
        }
    }
    let (files, shown) = match q.output_mode {
        "count" => (
            result.counts.len(),
            format!("{} matching lines in ", result.total_count),
        ),
        "files_only" => (result.files.len(), String::new()),
        _ => (
            result
                .matches
                .iter()
                .map(|m| &m.0)
                .collect::<HashSet<_>>()
                .len(),
            format!("{} result rows in ", result.total_count),
        ),
    };
    let mut note = format!(
        "Complete: {shown}{files} files in the requested search scope under {}.",
        q.path
    );
    if !q.hidden {
        match extra{
            Some(x) if x.total>0=>note.push_str(&format!(" {} more hidden file(s) match, not shown: {}.",x.total,x.describe(5))),
            Some(_)=>note.push_str(" No additional matches in checked hidden files (dependency, build and backup trees excluded)."),
            None=>note.push_str(" Hidden files were not verified."),
        }
    }
    result.complete = Some(note);
}

pub(super) fn search(
    workspace: &Workspace,
    q: &SearchRequest<'_>,
    access: &SearchAccess<'_>,
    authorize: impl FnMut(&str) -> Result<(), String>,
) -> Result<SearchResult, String> {
    run(workspace, q, access, authorize)
}
fn run(
    source: &impl Source,
    q: &SearchRequest<'_>,
    access: &SearchAccess<'_>,
    authorize: impl FnMut(&str) -> Result<(), String>,
) -> Result<SearchResult, String> {
    if !matches!(q.target, "files" | "content")
        || !matches!(q.output_mode, "files_only" | "count" | "content")
        || q.pattern.len() > 4096
        || q.file_glob.is_some_and(|s| s.len() > 4096)
    {
        return Err("invalid search options".into());
    }
    let mut warnings = vec![];
    let roots = resolve_roots(source, q.path, access, authorize, &mut warnings)?;
    let mut inventory = collect(source, q, access, roots)?;
    let mut result = SearchResult::default();
    if inventory.limited {
        result.limit_reason = Some("search entry limit reached".into())
    }
    let page = q.offset..q.offset.saturating_add(q.limit.clamp(1, 2000));
    let mut remaining = MAX_BYTES;
    let mut matching_files = 0;
    let mut hints = Hints::default();
    for (path, _) in &inventory.files {
        access.check()?;
        if q.target == "files" {
            if page.contains(&result.total_count) {
                result.files.push(path.clone())
            }
            result.total_count += 1;
            continue;
        }
        if has_binary_extension(path) {
            continue;
        }
        let Some(bytes) = source.read(path) else {
            inventory.skipped.add(path);
            continue;
        };
        if bytes.len() > remaining {
            result.limit_reason = Some("search byte limit reached".into());
            break;
        }
        remaining -= bytes.len();
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if text.contains('\0') {
            continue;
        }
        let hits = scan_lines(q, access, path, text, &page, &mut result, &mut hints)?;
        if hits == 0 || q.output_mode == "content" {
            continue;
        }
        if page.contains(&matching_files) {
            if q.output_mode == "count" {
                result.counts.insert(path.clone(), hits);
            } else {
                result.files.push(path.clone())
            }
        }
        matching_files += 1;
        result.total_count += hits;
    }
    let rows = if q.target == "content" && q.output_mode == "count" {
        matching_files
    } else {
        result.total_count
    };
    if rows > page.end {
        result.next_offset = Some(page.end)
    }
    result.truncated = result.limit_reason.is_some() || result.next_offset.is_some();
    if inventory.skipped.total > 0 {
        warnings.insert(
            0,
            format!(
                "Skipped {} unreadable path(s): {}. Results may be incomplete.",
                inventory.skipped.total,
                inventory.skipped.describe(3)
            ),
        )
    }
    if !warnings.is_empty() {
        result.warning = Some(warnings.join(" "));
    } else if q.target == "content" && !result.truncated && q.offset == 0 && !inventory.denied {
        let extra = if access.check_hidden && !q.hidden && !inventory.probe_limited {
            let visible = inventory
                .files
                .iter()
                .map(|(name, _)| name.as_str())
                .collect();
            hidden_matches(source, q, access, inventory.hidden, &visible)
        } else {
            None
        };
        diagnose(q, &mut result, hints, extra)
    }
    access.check()?;
    Ok(result)
}

pub const ORDERED_MACOS_TCC_PROTECTED_HOME_DIRS: &[&str] = &[
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
];

pub fn lookup_output_mode_flags(key: &str) -> Option<&'static str> {
    match key {
        "files_only" => Some("-l"),
        "count" => Some("-c"),
        _ => None,
    }
}

crate::native::patterns::compiled!(
    SEARCH_TIMEOUT_MARKER_PATTERN,
    r#"\n?\[Command timed out after \d+s\]\s*$"#
);

crate::native::patterns::compiled!(
    SEARCH_OUTPUT_PATTERN,
    r#"\A(?:^([A-Za-z]:)?[^\s:][^\n]*?[:\-]\d|^[^\s:][^\s]*$)"#
);

pub const FILENAME_SEARCH_WAIT_SECONDS: f64 = 0.05;
pub const STDERR_RETAIN_BYTES: usize = 64 * 1024;
pub const PREVIEW_CHARS: usize = 500;
pub const MATCH_WINDOW_ROWS: usize = 20;

crate::native::inputs::required! {
    Skip {
        skipped_omitted,
        skipped_paths,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ExistsProbe {
        exists ["exists"],
        not_found ["not_found"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap, time::Duration};

    // Deterministic metadata and failures without relying on local file permissions.
    #[derive(Default)]
    struct Tree {
        entries: BTreeMap<String, (Info, Vec<u8>)>,
        events: RefCell<Vec<String>>,
        denied: HashSet<String>,
    }
    impl Tree {
        fn new(files: &[(&str, &str)]) -> Self {
            let mut tree = Tree::default();
            for (i, (path, body)) in files.iter().enumerate() {
                let info = Info {
                    time: SystemTime::UNIX_EPOCH + Duration::from_secs(i as u64),
                    dir: false,
                    len: body.len() as u64,
                };
                tree.entries
                    .insert(path.to_string(), (info, body.as_bytes().to_vec()));
                let mut name = *path;
                while !name.is_empty() {
                    name = name.rsplit_once('/').map_or("", |p| p.0);
                    tree.entries
                        .insert(name.to_string(), (Info { dir: true, ..info }, vec![]));
                }
            }
            tree
        }
        fn event(&self, op: &str, path: &str) -> io::Result<()> {
            self.events.borrow_mut().push(format!("{op}:{path}"));
            if self.denied.contains(path) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok(())
        }
        fn go(&self, q: &SearchRequest<'_>) -> SearchResult {
            run(self, q, &access(), |_| Ok(())).unwrap()
        }
    }
    impl Source for Tree {
        fn info(&self, path: &str) -> io::Result<Info> {
            self.event("info", path)?;
            self.entries
                .get(path)
                .map(|(info, _)| *info)
                .ok_or(io::ErrorKind::NotFound.into())
        }
        fn children(&self, dir: &str) -> io::Result<Vec<(String, Info)>> {
            self.event("list", dir)?;
            Ok(self
                .entries
                .iter()
                .filter_map(|(path, (info, _))| {
                    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
                    (parent == dir && !name.is_empty()).then(|| (name.to_string(), *info))
                })
                .collect())
        }
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            self.event("read", path).ok()?;
            Some(self.entries.get(path)?.1.clone())
        }
    }
    fn query(path: &str) -> SearchRequest<'_> {
        SearchRequest {
            pattern: "hit",
            path,
            target: "content",
            file_glob: None,
            output_mode: "content",
            context: 0,
            modified: false,
            offset: 0,
            limit: 50,
            hidden: false,
        }
    }
    fn access() -> SearchAccess<'static> {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        SearchAccess {
            allows: &|_| true,
            matcher: None,
            deadline: Instant::now() + Duration::from_secs(5),
            cancel: &RUNNING,
            check_hidden: false,
        }
    }
    fn check(tree: &Tree, q: &SearchRequest<'_>) -> SearchResult {
        run(
            tree,
            q,
            &SearchAccess {
                check_hidden: true,
                ..access()
            },
            |_| Ok(()),
        )
        .unwrap()
    }
    #[test]
    fn literal_names_take_priority() {
        for name in ["one two", "one, two", "a, b/c"] {
            let t = Tree::new(&[(name, "hit"), ("one", "hit"), ("two", "hit")]);
            let r = run(&t, &query(name), &access(), |_| panic!()).unwrap();
            assert_eq!(r.matches[0].0, name);
            assert!(r.warning.is_none());
        }
    }
    #[test]
    fn denied_literal_does_not_split() {
        let mut t = Tree::new(&[("a", "hit"), ("b", "hit")]);
        t.denied.insert("a b".into());
        assert!(run(&t, &query("a b"), &access(), |_| panic!()).is_err());
        assert_eq!(*t.events.borrow(), ["info:a b"]);
    }
    #[test]
    fn part_gate_runs_before_lookup_or_traversal() {
        let t = Tree::new(&[("public/a", "hit"), ("private/b", "hit")]);
        let mut calls = vec![];
        assert!(run(&t, &query("public private"), &access(), |s| {
            calls.push(s.to_owned());
            if s == "private" {
                Err("denied".into())
            } else {
                Ok(())
            }
        })
        .is_err());
        assert_eq!(calls, ["public", "private"]);
        assert_eq!(*t.events.borrow(), ["info:public private", "info:public"]);
    }
    #[test]
    fn invalid_split_targets_fail_closed() {
        let t = Tree::new(&[("a", "hit")]);
        for name in [
            "a, ../bad",
            "a, /tmp",
            "a, .env",
            "a .ssh",
            "a, secret.pem",
            "a, .",
            "a, b",
        ] {
            let r = run(
                &t,
                &query(name),
                &SearchAccess {
                    allows: &|p| p != "." && p != "b",
                    ..access()
                },
                |_| Ok(()),
            );
            assert!(r.is_err(), "{name}")
        }
        assert!(t.events.borrow().iter().all(|e| e.starts_with("info:")));
    }
    #[test]
    fn missing_roots_and_root_limit() {
        let t = Tree::new(&[("a", "hit")]);
        for name in ["no such file".to_owned(), vec!["a"; 65].join(",")] {
            assert!(run(&t, &query(&name), &access(), |_| Ok(())).is_err())
        }
        let r = t.go(&query("a, b, c, d, e, f"));
        assert_eq!(r.total_count, 1);
        assert!(r.warning.unwrap().contains("b, c, d (+2 more)"));
        assert!(r.complete.is_none())
    }
    #[test]
    fn comma_keeps_internal_spaces_and_deduplicates_overlap() {
        let t = Tree::new(&[("my dir/a", "hit"), ("my dir/b", "hit"), ("other", "hit")]);
        let r = t.go(&query("my dir, my dir/a, other, other"));
        assert_eq!(r.total_count, 3);
        assert_eq!(
            t.events
                .borrow()
                .iter()
                .filter(|e| e.starts_with("read:"))
                .count(),
            3
        );
    }
    #[test]
    fn modified_files_across_roots_share_one_page() {
        let t = Tree::new(&[
            ("a/old.rs", ""),
            ("b/new.rs", ""),
            ("a/last.rs", ""),
            ("b/ignore.md", ""),
        ]);
        let mut q = SearchRequest {
            pattern: "*.rs",
            target: "files",
            modified: true,
            limit: 1,
            ..query("a b")
        };
        for (i, name) in ["a/last.rs", "b/new.rs", "a/old.rs"].iter().enumerate() {
            q.offset = i;
            let r = t.go(&q);
            assert_eq!(r.files, [*name]);
            assert_eq!(r.total_count, 3);
            assert_eq!(r.truncated, i < 2);
            assert_eq!(r.next_offset, (i < 2).then_some(i + 1));
        }
        assert!(!t.events.borrow().iter().any(|e| e.starts_with("read:")))
    }
    #[test]
    fn explicit_files_respect_globs() {
        let t = Tree::new(&[("a.txt", "hit")]);
        let q = SearchRequest {
            file_glob: Some("*.rs"),
            ..query("a.txt")
        };
        assert_eq!(t.go(&q).total_count, 0);
        assert!(!t.events.borrow().iter().any(|e| e.starts_with("read:")))
    }
    #[test]
    fn counts_page_by_file_but_total_matching_lines() {
        let t = Tree::new(&[("a", "hit\nhit\nhit"), ("b", "no\nhit\nhit"), ("c", "no")]);
        let mut q = SearchRequest {
            output_mode: "count",
            limit: 1,
            ..query(".")
        };
        let r = t.go(&q);
        assert_eq!(r.total_count, 5);
        assert_eq!(r.counts["a"], 3);
        assert!(r.to_dict(false)["_hint"]
            .as_str()
            .unwrap()
            .contains("offset=1"));
        q.offset = 1;
        let r = t.go(&q);
        assert_eq!(r.counts["b"], 2);
        assert!(!r.truncated && r.complete.is_none());
        q.offset = 0;
        q.limit = 2;
        let r = t.go(&q);
        assert!(!r.truncated);
        assert!(r.complete.unwrap().contains("5 matching lines in 2 files"))
    }
    #[test]
    fn context_is_merged_before_offset_and_densification() {
        let t = Tree::new(&[("a", "before\nhit\n  code  \nhit\nend\nout")]);
        let mut q = SearchRequest {
            context: 1,
            ..query(".")
        };
        let r = t.go(&q);
        assert_eq!(r.total_count, 5);
        assert_eq!(
            r.to_dict(true)["matches_text"],
            "a\n  1: before\n  2: hit\n  3:   code\n  4: hit\n  5: end"
        );
        q.offset = 2;
        q.limit = 2;
        let r = t.go(&q);
        assert_eq!(r.matches[0].1, 3);
        assert_eq!(r.matches[1].1, 4);
        assert_eq!(r.total_count, 5);
        assert!(r.complete.is_none() && r.truncated)
    }
    #[test]
    fn files_only_counts_once_and_omits_binary() {
        let t = Tree::new(&[("a", "hit\nhit"), ("b.zip", "hit"), ("d", "hit\0")]);
        let r = t.go(&SearchRequest {
            output_mode: "files_only",
            ..query(".")
        });
        assert_eq!(r.total_count, 1);
        assert_eq!(r.files, ["a"]);
        assert!(r.complete.unwrap().contains("1 files"))
    }
    #[test]
    fn unreadable_summary_is_bounded() {
        let mut t = Tree::new(&[
            ("a", "hit"),
            ("b", "hit"),
            ("c", "hit"),
            ("d", "hit"),
            ("e/f", "hit"),
        ]);
        t.denied.extend(["b", "c", "d", "e"].map(str::to_owned));
        let r = t.go(&query("."));
        assert_eq!(r.total_count, 1);
        assert!(r.complete.is_none());
        let warning = r.warning.unwrap();
        assert!(warning.contains("4 unreadable") && warning.contains("(+1 more)"))
    }
    #[test]
    fn omitted_paths_are_not_reported() {
        let t = Tree::new(&[("private/a", "hit"), ("public", "hit"), (".env", "hit")]);
        let r = run(
            &t,
            &SearchRequest {
                hidden: true,
                ..query(".")
            },
            &SearchAccess {
                allows: &|s| s != "private",
                ..access()
            },
            |_| Ok(()),
        )
        .unwrap();
        assert!(r.complete.is_none() && r.warning.is_none());
        assert_eq!(r.total_count, 1);
        assert!(!t
            .events
            .borrow()
            .iter()
            .any(|e| e.contains("private") || e.contains(".env")))
    }

    #[test]
    fn hidden_diagnostics_require_host_permission() {
        let t = Tree::new(&[("src/a", "hit"), (".extra/a", "hit")]);
        let r = t.go(&query("."));
        assert!(r.complete.unwrap().contains("not verified"));
        assert!(!t.events.borrow().iter().any(|e| e.contains(".extra")));
        let r = check(&t, &query("."));
        assert_eq!(r.total_count, 1);
        assert!(r.complete.unwrap().contains(".extra/a"));
        assert_eq!(
            t.go(&SearchRequest {
                hidden: true,
                ..query(".")
            })
            .total_count,
            2
        )
    }
    #[test]
    fn probe_prunes_but_explicit_search_can_reach_archives() {
        let t = Tree::new(&[
            (".archive/a", "hit"),
            ("vendor/.old/a", "hit"),
            (".hidden/backup/old", "hit"),
            (".hidden/Backup/live", "hit"),
        ]);
        let r = check(&t, &query("."));
        let warning = r.warning.unwrap();
        assert!(warning.contains(".hidden/Backup/live"));
        assert!(!warning.contains(".archive") && !warning.contains("old"));
        assert!(!t
            .events
            .borrow()
            .iter()
            .any(|e| e.contains(".archive") || e.contains("old") || e.contains("/backup")));
        assert_eq!(t.go(&query(".archive")).total_count, 1);
        assert_eq!(t.go(&query(".archive/a")).total_count, 1)
    }
    #[test]
    fn hidden_probe_never_overrides_page_or_glob() {
        let t = Tree::new(&[("a.rs", "hit\nhit"), (".side.md", "hit")]);
        let r = check(
            &t,
            &SearchRequest {
                limit: 1,
                ..query(".")
            },
        );
        assert!(r.truncated && r.complete.is_none());
        let r = check(
            &t,
            &SearchRequest {
                file_glob: Some("*.rs"),
                ..query(".")
            },
        );
        assert!(r.complete.unwrap().contains("No additional"));
        assert!(!t.events.borrow().iter().any(|e| e.contains(".side")))
    }
    #[test]
    fn probe_failure_is_not_a_negative_result() {
        let mut t = Tree::new(&[(".large", "hit"), ("a", "hit")]);
        t.entries.get_mut(".large").unwrap().0.len = MAX_PROBE_BYTES as u64 + 1;
        let r = check(&t, &query("."));
        assert!(r.complete.unwrap().contains("not verified"));
        assert_eq!(r.total_count, 1);
        assert!(!t.events.borrow().iter().any(|e| e.contains(".large")))
    }
    #[test]
    fn no_match_diagnostics_are_ordered() {
        let t = Tree::new(&[("a", "HiT"), (".side", "hit")]);
        let r = check(&t, &query("."));
        assert!(r.warning.unwrap().contains("case-insensitive"));
        let t = Tree::new(&[("a", "x[0]")]);
        let q = SearchRequest {
            pattern: "x[0]",
            ..query(".")
        };
        let r = run(
            &t,
            &q,
            &SearchAccess {
                matcher: Some(&|_, _| false),
                ..access()
            },
            |_| Ok(()),
        )
        .unwrap();
        assert!(r.warning.unwrap().contains("literal"));
        assert_eq!(t.go(&q).total_count, 1)
    }
    #[test]
    fn odd_newline_escape_only_for_misses() {
        for n in 0..9 {
            let pattern = format!("a{}nb", "\\".repeat(n));
            assert_eq!(newline_pattern(&pattern), n % 2 == 1)
        }
        assert!(newline_pattern("a\nb"));
        let t = Tree::new(&[("a", r"a\nb")]);
        let mut q = SearchRequest {
            pattern: r"a\nb",
            ..query(".")
        };
        assert!(t.go(&q).warning.is_none());
        q.pattern = r"c\nd";
        assert!(t.go(&q).warning.unwrap().contains("line-oriented"))
    }
    #[test]
    fn cancelled_and_expired_do_not_probe() {
        let t = Tree::new(&[("a", "hit")]);
        let stopped = AtomicBool::new(true);
        for a in [
            SearchAccess {
                cancel: &stopped,
                ..access()
            },
            SearchAccess {
                deadline: Instant::now(),
                ..access()
            },
        ] {
            assert!(run(&t, &query("."), &a, |_| Ok(())).is_err());
        }
        assert!(t.events.borrow().is_empty())
    }
    #[test]
    fn cancelled_during_last_match_discards_output() {
        let t = Tree::new(&[("a", "hit")]);
        let stopped = AtomicBool::new(false);
        let matcher = |_: &str, _: &str| {
            stopped.store(true, Ordering::Release);
            true
        };
        assert!(run(
            &t,
            &query("."),
            &SearchAccess {
                cancel: &stopped,
                matcher: Some(&matcher),
                ..access()
            },
            |_| Ok(())
        )
        .is_err())
    }
    #[test]
    fn unicode_preview_and_glob() {
        let line = format!("{}hit{}", "文".repeat(800), "字".repeat(800));
        let t = Tree::new(&[("資料/一.md", &line)]);
        let r = t.go(&SearchRequest {
            file_glob: Some("資料/?.md"),
            ..query(".")
        });
        let s = &r.matches[0].2;
        assert!(s.starts_with('…') && s.ends_with('…') && s.contains("hit"));
        assert_eq!(s.chars().count(), 502)
    }
}
