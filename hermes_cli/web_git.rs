//! Read-only Git dashboard data. The host selects an entire repository;
//! HTTP clients cannot supply command arguments or trigger a subprocess.
use crate::tui_gateway::git_probe::run_git;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

#[derive(Default)]
pub struct Inventory {
    pub worktrees: Vec<Value>,
    pub branches: Vec<Value>,
    pub bases: Vec<Value>,
    pub default_branch: Option<String>,
}

fn ref_names(raw: &str) -> impl Iterator<Item = &str> {
    raw.lines()
        .filter_map(|s| s.split('\t').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
fn worktrees(raw: &str) -> Vec<Value> {
    let mut trees = Vec::new();
    for line in raw.lines() {
        if let Some(dir) = line.strip_prefix("worktree ") {
            trees.push(json!({"path":dir.trim(),"branch":null,"isMain":trees.is_empty(),"detached":false,"locked":false}));
            continue;
        }
        let Some(row) = trees.last_mut() else {
            continue;
        };
        if let Some(branch) = line.strip_prefix("branch ") {
            row["branch"] = branch
                .trim()
                .strip_prefix("refs/heads/")
                .unwrap_or(branch.trim())
                .into()
        } else if line == "detached" {
            row["detached"] = true.into()
        } else if line == "locked" || line.starts_with("locked ") {
            row["locked"] = true.into()
        }
    }
    trees
}

impl Inventory {
    /// Probe only a host-approved repository root. Reject parent discovery
    /// so an empty project inside a checkout cannot borrow its parent's refs.
    pub fn probe(root: &Path) -> Self {
        let Some(cwd) = root.to_str() else {
            return Self::default();
        };
        if !root.is_absolute()
            || !root
                .join(".git")
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir() || m.is_file())
            || Path::new(&run_git(cwd, &["rev-parse", "--show-toplevel"])) != root
        {
            return Self::default();
        }
        let refs = |patterns: &[&str]| {
            let mut args = vec![
                "for-each-ref",
                "--format=%(refname:short)",
                "--sort=-committerdate",
            ];
            args.extend_from_slice(patterns);
            run_git(cwd, &args)
        };
        Self::parse(
            &refs(&["refs/heads"]),
            &refs(&["refs/remotes"]),
            &refs(&["refs/heads", "refs/remotes"]),
            &run_git(cwd, &["worktree", "list", "--porcelain"]),
            &run_git(
                cwd,
                &[
                    "symbolic-ref",
                    "--quiet",
                    "--short",
                    "refs/remotes/origin/HEAD",
                ],
            ),
            &run_git(cwd, &["config", "--get", "init.defaultBranch"]),
        )
    }
    /// Ref inputs are newest-first. Combined order for comparisons comes
    /// directly from Git instead of concatenating the two namespaces.
    pub fn parse(
        local: &str,
        remote: &str,
        combined: &str,
        trees: &str,
        origin: &str,
        configured: &str,
    ) -> Self {
        let worktrees = worktrees(trees);
        let paths: HashMap<_, _> = worktrees
            .iter()
            .filter_map(|v| Some((v["branch"].as_str()?, v["path"].as_str()?)))
            .collect();
        let locals: HashSet<_> = ref_names(local).collect();
        let remote_names: HashSet<_> = ref_names(remote).collect();
        let origin = origin.trim();
        let origin = (!origin.is_empty() && origin != "origin/HEAD").then_some(origin);
        let trunk = origin.map(|s| s.strip_prefix("origin/").unwrap_or(s));
        let primary = ["main", "master"].into_iter().find(|s| locals.contains(s));
        let default_branch = trunk
            .or(primary)
            .or_else(|| {
                ["main", "master"]
                    .into_iter()
                    .find(|s| remote_names.contains(format!("origin/{s}").as_str()))
            })
            .map(str::to_owned);
        let configured = configured.trim();
        let picker = trunk
            .or_else(|| (!configured.is_empty()).then_some(configured))
            .or(primary);
        let mut branches = vec![];
        if !locals.is_empty() {
            for name in ref_names(local) {
                branches.push(json!({"name":name,"checkedOut":paths.contains_key(name),"isDefault":picker==Some(name),"isRemote":false,"worktreePath":paths.get(name)}))
            }
            for name in ref_names(remote) {
                let short = name.split_once('/').map_or(name, |(_, rest)| rest);
                if name.ends_with("/HEAD") || locals.contains(short) {
                    continue;
                }
                branches.push(json!({"name":name,"checkedOut":false,"isDefault":false,"isRemote":true,"worktreePath":null}))
            }
        }
        let base = origin.or(picker);
        let bases=ref_names(combined).map(|name|json!({"name":name,"isRemote":name.starts_with("origin/"),"isDefault":Some(name)==base})).collect();
        Self {
            worktrees,
            branches,
            bases,
            default_branch,
        }
    }
}
pub fn resolve_rename_path(raw: &str) -> String {
    let path = raw.trim();
    if let Some((head, tail)) = path.split_once('{') {
        if let Some((inner, suffix)) = tail.split_once('}') {
            if let Some((_, to)) = inner.split_once(" => ") {
                return format!("{head}{to}{suffix}").replace("//", "/");
            }
        }
    }
    path.rsplit(" => ").next().unwrap_or(path).trim().to_owned()
}
fn numstat(raw: &str) -> BTreeMap<String, (u64, u64)> {
    raw.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let added = parts.next()?.parse().unwrap_or(0);
            let removed = parts.next()?.parse().unwrap_or(0);
            Some((resolve_rename_path(parts.next()?), (added, removed)))
        })
        .collect()
}
pub fn untracked_lines(data: &[u8]) -> u64 {
    if data.len() > 1024 * 1024 || data.contains(&0) {
        return 0;
    }
    data.iter().filter(|&&b| b == b'\n').count() as u64
        + u64::from(!data.is_empty() && !data.ends_with(b"\n"))
}

struct Entry<'a> {
    tag: &'a str,
    xy: &'a str,
    path: &'a str,
}
impl Entry<'_> {
    fn staged(&self) -> bool {
        matches!(self.tag, "1" | "2") && !matches!(self.xy.as_bytes()[0], b'.' | b'?')
    }
    fn unstaged(&self) -> bool {
        self.tag == "?"
            || matches!(self.tag, "1" | "2") && !matches!(self.xy.as_bytes()[1], b'.' | b'?')
    }
    fn letter(&self) -> char {
        match self.tag {
            "u" => 'U',
            "?" => '?',
            _ => self
                .xy
                .chars()
                .find(|&c| c != '.')
                .unwrap_or('M')
                .to_ascii_uppercase(),
        }
    }
}
#[derive(Default)]
pub struct Changes {
    pub status: Value,
    pub review: Value,
}
impl Changes {
    /// Provide porcelain v2 with --branch -z, and numstats against HEAD,
    /// the index and the working tree. The caller supplies line counts for
    /// permitted untracked files, never a file-open callback on a Git path.
    pub fn parse(
        raw: &str,
        against_head: &str,
        index: &str,
        working: &str,
        untracked: &BTreeMap<String, u64>,
        default: Option<&str>,
    ) -> Self {
        let mut branch = None;
        let (mut detached, mut ahead, mut behind) = (false, 0u64, 0u64);
        let mut entries = vec![];
        let mut records = raw.split('\0');
        while let Some(rec) = records.next() {
            if let Some(name) = rec.strip_prefix("# branch.head ") {
                detached = name == "(detached)";
                branch = (!detached).then_some(name);
                continue;
            }
            if let Some(ab) = rec.strip_prefix("# branch.ab ") {
                for item in ab.split_whitespace() {
                    if let Some(n) = item.strip_prefix('+') {
                        ahead = n.parse().unwrap_or_default()
                    }
                    if let Some(n) = item.strip_prefix('-') {
                        behind = n.parse().unwrap_or_default()
                    }
                }
                continue;
            }
            if let Some(path) = rec.strip_prefix("? ").filter(|s| !s.is_empty()) {
                entries.push(Entry {
                    tag: "?",
                    xy: "??",
                    path,
                });
                continue;
            }
            let Some((tag, rest)) = rec.split_once(' ') else {
                continue;
            };
            let fields = match tag {
                "1" => 8,
                "2" => {
                    records.next();
                    9
                }
                "u" => 10,
                _ => continue,
            };
            let mut parts = rest.splitn(fields, ' ');
            let Some(xy) = parts.next().filter(|s| s.len() == 2 && s.is_ascii()) else {
                continue;
            };
            if let Some(path) = parts.nth(fields - 2).filter(|s| !s.is_empty()) {
                entries.push(Entry { tag, xy, path })
            }
        }
        let totals = numstat(against_head);
        let (mut added, removed) = totals.values().fold((0u64, 0u64), |(a, r), (x, y)| {
            (a.saturating_add(*x), r.saturating_add(*y))
        });
        let staged = numstat(index);
        let unstaged = numstat(working);
        let mut files = vec![];
        let mut review = vec![];
        for (i, e) in entries.iter().enumerate() {
            let path = e.path;
            let new = e.tag == "?";
            if i < 200 {
                files.push(json!({"path":path,"staged":e.staged(),"unstaged":e.unstaged(),"untracked":new,"conflicted":e.tag=="u"}))
            }
            let (sa, sr) = staged.get(path).copied().unwrap_or_default();
            let (ua, ur) = unstaged.get(path).copied().unwrap_or_default();
            let mut plus = sa.saturating_add(ua);
            let minus = sr.saturating_add(ur);
            if new {
                let n = untracked.get(path).copied().unwrap_or_default();
                if i < 500 {
                    added = added.saturating_add(n)
                }
                if plus == 0 && minus == 0 {
                    plus = n
                }
            }
            review.push(json!({"path":path,"added":plus,"removed":minus,"status":e.letter(),"staged":e.staged()}))
        }
        review.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        let status = json!({"branch":branch,"defaultBranch":default,"detached":detached,"ahead":ahead,"behind":behind,
            "changed":entries.len(),"added":added,"removed":removed,"files":files,
            "staged":entries.iter().filter(|e|e.staged()).count(),"unstaged":entries.iter().filter(|e|e.unstaged()).count(),
            "untracked":entries.iter().filter(|e|e.tag=="?").count(),"conflicted":entries.iter().filter(|e|e.tag=="u").count()});
        Self {
            status,
            review: json!({"files":review,"base":null}),
        }
    }
}

/// A file patch is supplied by the host after its path checks. Use
/// --no-renames when collecting each side so an allowed destination
/// cannot carry the contents of an excluded source.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Head,
    Index,
    Working,
    New,
}
#[derive(Default)]
pub struct Comparison {
    counts: BTreeMap<String, (u64, u64)>,
    patches: BTreeMap<String, String>,
}
impl Comparison {
    pub fn new(stats: &str) -> Self {
        Self {
            counts: numstat(stats),
            patches: BTreeMap::new(),
        }
    }
    pub fn patch(&mut self, path: &str, diff: String) {
        if self.counts.contains_key(path) {
            self.patches.insert(path.into(), diff);
        }
    }
}
#[derive(Default)]
pub struct Review {
    revisions: HashMap<String, String>,
    patches: BTreeMap<Side, BTreeMap<String, String>>,
    branch: Option<(String, Comparison)>,
    turns: HashMap<String, Comparison>,
    recent: String,
}
fn valid_revision(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && !name.starts_with('-')
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}
impl Review {
    pub fn set_revision(&mut self, name: &str, sha: &str) -> bool {
        if !valid_revision(name)
            || !matches!(sha.len(), 40 | 64)
            || !sha.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return false;
        }
        self.revisions.insert(name.into(), sha.into());
        true
    }
    pub fn revision(&self, name: &str) -> Result<Option<&str>, u16> {
        let name = if name.is_empty() { "HEAD" } else { name };
        if !valid_revision(name) {
            return Err(400);
        }
        Ok(self.revisions.get(name).map(String::as_str))
    }
    pub fn set_branch(&mut self, base: &str, comparison: Comparison) -> bool {
        if !valid_revision(base) {
            return false;
        }
        self.branch = Some((base.into(), comparison));
        true
    }
    pub fn set_turn(&mut self, base: &str, comparison: Comparison) -> bool {
        if !valid_revision(base) {
            return false;
        }
        self.turns.insert(base.into(), comparison);
        true
    }
    pub fn set_recent(&mut self, subjects: &str) {
        self.recent = subjects
            .lines()
            .take(10)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned()
    }
    pub fn patch(&mut self, side: Side, path: &str, diff: String) {
        self.patches
            .entry(side)
            .or_default()
            .insert(path.into(), diff);
    }
    fn lookup(&self, side: Side, path: &str) -> &str {
        self.patches
            .get(&side)
            .and_then(|p| p.get(path))
            .map_or("", String::as_str)
    }
    /// New files are provided explicitly. Never synthesize a new file
    /// from a request for a clean or absent tracked path.
    pub fn diff(&self, side: Side, path: &str) -> &str {
        let diff = self.lookup(side, path);
        if matches!(side, Side::Working | Side::Head) && diff.trim().is_empty() {
            self.lookup(Side::New, path)
        } else {
            diff
        }
    }
    pub fn comparison<'a>(
        &'a self,
        scope: &str,
        base: &str,
    ) -> Result<Option<(&'a str, &'a Comparison)>, u16> {
        match scope {
            "branch" => Ok(self.branch.as_ref().map(|(b, c)| (b.as_str(), c))),
            "lastTurn" if base.is_empty() => Ok(None),
            "lastTurn" if valid_revision(base) => {
                Ok(self.turns.get_key_value(base).map(|(b, c)| (b.as_str(), c)))
            }
            _ => Err(400),
        }
    }
    pub fn comparison_diff(&self, scope: &str, base: &str, path: &str) -> Result<&str, u16> {
        Ok(self
            .comparison(scope, base)?
            .and_then(|(_, c)| c.patches.get(path))
            .map_or("", String::as_str))
    }
    pub fn list(
        &self,
        scope: &str,
        base: &str,
        changes: Option<&Changes>,
        allowed: impl Fn(&str) -> bool,
    ) -> Result<Value, u16> {
        let mut files = BTreeMap::new();
        let mut selected = None;
        if scope != "uncommitted" {
            let Some((key, c)) = self.comparison(scope, base)? else {
                return Ok(json!({"base":null,"files":[]}));
            };
            selected = Some(key);
            for (path, (added, removed)) in &c.counts {
                if allowed(path) {
                    files.insert(path.as_str(),json!({"path":path,"added":added,"removed":removed,"status":"M","staged":false}));
                }
            }
        }
        if scope != "branch" {
            if let Some(changes) = changes {
                for row in changes.review["files"].as_array().into_iter().flatten() {
                    let Some(path) = row["path"].as_str() else {
                        continue;
                    };
                    if (scope == "uncommitted" || row["status"] == "?") && allowed(path) {
                        files.entry(path).or_insert_with(|| row.clone());
                    }
                }
            }
        }
        Ok(json!({"files":files.into_values().collect::<Vec<_>>(),"base":selected}))
    }
    pub fn context(&self, changes: Option<&Changes>, allowed: impl Fn(&str) -> bool) -> Value {
        use std::fmt::Write;
        const MAX: usize = 120_000;
        let Some(changes) = changes else {
            return json!({"diff":"","recent":""});
        };
        let side = if changes.status["staged"].as_u64().unwrap_or_default() > 0 {
            Side::Index
        } else {
            Side::Head
        };
        let mut text = String::new();
        let mut length = 0usize;
        if let Some(parts) = self.patches.get(&side) {
            for (path, patch) in parts {
                if !allowed(path) {
                    continue;
                }
                text.extend(patch.chars().take(MAX.saturating_sub(length)));
                length += patch.chars().count();
            }
        }
        if length > MAX {
            let _ = writeln!(text, "\n# diff truncated: {} chars omitted", length - MAX);
        }
        let mut total = 0;
        for path in changes.review["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["status"] == "?")
            .filter_map(|row| row["path"].as_str())
            .filter(|name| allowed(name))
        {
            if total == 0 {
                text.push_str("\n# New (untracked) files:\n")
            }
            if total < 80 {
                let _ = writeln!(text, "#   {path}");
            }
            total += 1
        }
        if total > 80 {
            let _ = writeln!(text, "#   ... {} more omitted", total - 80);
        }
        json!({"diff":text,"recent":self.recent})
    }
}

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// The reader is bound by the host to a specific credential scope. It
/// never receives a command name, a filesystem path or a URL from HTTP.
pub struct PullQuery(String);
impl PullQuery {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
pub trait PullReader: Sync {
    fn auth(&self) -> Login;
    fn current(&self) -> Option<Value>;
    fn query(&self, graphql: &PullQuery) -> Option<Value>;
    fn clock(&self) -> Instant {
        Instant::now()
    }
}
#[derive(Clone, Copy, Default)]
pub struct Login {
    pub available: bool,
    pub authenticated: bool,
}
#[derive(Default)]
pub struct LoginCache {
    current: Mutex<Option<(Instant, Instant, Login)>>,
}
impl LoginCache {
    pub fn get(&self, reader: &dyn PullReader, refresh: bool) -> Login {
        let asked = reader.clock();
        // A refresh arriving during an older probe must see a new answer.
        let Ok(mut guard) = self.current.lock() else {
            return Login::default();
        };
        if let Some((started, finished, value)) = *guard {
            let reusable = if refresh {
                started > asked
            } else {
                asked.saturating_duration_since(finished) < Duration::from_secs(300)
            };
            if reusable {
                return value;
            }
        }
        let start = reader.clock();
        let mut value = reader.auth();
        value.authenticated &= value.available;
        *guard = Some((start, reader.clock(), value));
        value
    }
}

#[derive(Clone)]
pub struct Repository {
    owner: String,
    name: String,
}
impl Repository {
    pub fn new(owner: &str, name: &str) -> Result<Self, u16> {
        super::github_pr_preview::Reference::new(owner, name, "1")?;
        Ok(Self {
            owner: owner.trim().into(),
            name: name.trim().into(),
        })
    }
    fn url(&self, number: u64) -> String {
        format!(
            "https://github.com/{}/{}/pull/{number}",
            self.owner, self.name
        )
    }
    fn checked_url(&self, pr: &Value) -> Option<(u64, String)> {
        let number = pr["number"]
            .as_u64()
            .filter(|n| (1..=2147483647).contains(n))?;
        let expected = self.url(number);
        let actual = pr["url"].as_str()?.trim_end_matches('/');
        actual
            .eq_ignore_ascii_case(&expected)
            .then_some((number, expected))
    }
    pub fn ship_info(&self, reader: &dyn PullReader) -> Value {
        let login = reader.auth();
        let ready = login.available && login.authenticated;
        let pr = if ready {
            reader.current().and_then(|r| {
                let (number, url) = self.checked_url(&r)?;
                Some(json!({"number":number,"url":url,"state":r["state"].as_str()}))
            })
        } else {
            None
        };
        json!({"ghReady":ready,"pr":pr})
    }
    pub fn pulls(&self, reader: &dyn PullReader, branches: &[String], numbers: &[u64]) -> Value {
        let mut seen = HashSet::new();
        let wanted: Vec<_> = branches
            .iter()
            .map(String::as_str)
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 1024
                    && !s.chars().any(char::is_control)
                    && seen.insert(*s)
            })
            .take(300)
            .collect();
        let mut seen = HashSet::new();
        let requested: Vec<_> = numbers
            .iter()
            .copied()
            .filter(|n| (1..=2147483647).contains(n) && seen.insert(*n))
            .take(300)
            .collect();
        let empty = json!({"ghReady":false,"prs":[]});
        if wanted.is_empty() && requested.is_empty() {
            return empty;
        }
        let login = reader.auth();
        if !login.available || !login.authenticated {
            return empty;
        }
        let mut prs = vec![];
        for batch in wanted.chunks(50) {
            self.collect(reader, batch, &[], &mut prs);
        }
        for batch in requested.chunks(50) {
            self.collect(reader, &[], batch, &mut prs)
        }
        json!({"ghReady":true,"prs":prs})
    }
    fn collect(
        &self,
        reader: &dyn PullReader,
        branches: &[&str],
        numbers: &[u64],
        out: &mut Vec<Value>,
    ) {
        use std::fmt::Write;
        const FIELDS: &str = "number state isDraft isCrossRepository title url headRefName";
        let mut query = format!(
            "query {{ repository(owner: {}, name: {}) {{\n",
            json!(self.owner),
            json!(self.name)
        );
        for (i, name) in branches.iter().enumerate() {
            let _=writeln!(query,"b{i}: pullRequests(headRefName: {}, first: 5, orderBy: {{field: CREATED_AT, direction: DESC}}) {{ nodes {{ {FIELDS} }} }}",json!(name));
        }
        for (i, n) in numbers.iter().enumerate() {
            let _ = writeln!(query, "n{i}: pullRequest(number: {n}) {{ {FIELDS} }}");
        }
        query.push_str("} }");
        let Some(response) = reader.query(&PullQuery(query)) else {
            return;
        };
        let repo = &response["data"]["repository"];
        for (i, branch) in branches.iter().enumerate() {
            let candidates = &repo[format!("b{i}")]["nodes"];
            for pr in candidates.as_array().into_iter().flatten().take(5) {
                if pr["isCrossRepository"] != false || pr["headRefName"] != *branch {
                    continue;
                }
                if let Some(row) = self.badge(pr) {
                    out.push(row);
                    break;
                }
            }
        }
        for (i, n) in numbers.iter().enumerate() {
            let pr = &repo[format!("n{i}")];
            if pr["number"].as_u64() == Some(*n) {
                if let Some(row) = self.badge(pr) {
                    out.push(row)
                }
            }
        }
    }
    fn badge(&self, pr: &Value) -> Option<Value> {
        let branch = pr["headRefName"].as_str().filter(|s| !s.is_empty())?;
        let (number, url) = self.checked_url(pr)?;
        Some(
            json!({"branch":branch,"draft":pr["isDraft"]==true,"number":number,"url":url,
            "state":pr["state"].as_str().unwrap_or_default().to_ascii_lowercase(),"title":pr["title"].as_str().unwrap_or_default()}),
        )
    }
}

/// Explicitly configured GitHub CLI. No discovery of a system login,
/// ambient repository, credentials, or host overrides from a request.
pub struct GithubCli<'a> {
    executable: &'a str,
    repository: String,
    branch: &'a str,
    env: BTreeMap<String, String>,
}
impl<'a> GithubCli<'a> {
    pub fn new(
        executable: &'a str,
        repository: &Repository,
        branch: &'a str,
        profile_home: &Path,
        token: Option<&str>,
    ) -> Result<Self, u16> {
        if !Path::new(executable).is_absolute()
            || !profile_home.is_absolute()
            || profile_home.parent().is_none()
            || branch.len() > 1024
            || branch.starts_with('-')
            || branch.chars().any(char::is_control)
        {
            return Err(400);
        }
        let home = profile_home.to_str().ok_or(400u16)?;
        let subdir = |name: &str| profile_home.join(name).to_string_lossy().into_owned();
        let mut env = BTreeMap::from([
            ("HOME".into(), home.into()),
            ("GH_HOST".into(), "github.com".into()),
            ("GH_PROMPT_DISABLED".into(), "1".into()),
            ("GH_NO_UPDATE_NOTIFIER".into(), "1".into()),
            ("GH_NO_EXTENSION_UPDATE_NOTIFIER".into(), "1".into()),
            ("GH_CONFIG_DIR".into(), subdir(".config/gh")),
            ("GH_CACHE_DIR".into(), subdir(".cache/gh")),
            ("GH_PAGER".into(), "cat".into()),
            ("NO_COLOR".into(), "1".into()),
        ]);
        if let Some(token) = token {
            if token.is_empty() || token.chars().any(char::is_control) {
                return Err(400);
            }
            env.insert("GH_TOKEN".into(), token.into());
        }
        let repository = format!("{}/{}", repository.owner, repository.name);
        Ok(Self {
            executable,
            repository,
            branch,
            env,
        })
    }
    fn run(&self, args: &[&str], timeout: u64) -> Option<String> {
        let done = crate::utils::git::run_git(
            args,
            None,
            Some(&self.env),
            Duration::from_secs(timeout),
            Some(self.executable),
        )
        .ok()?;
        done.status.success().then_some(done.stdout)
    }
}
impl PullReader for GithubCli<'_> {
    fn auth(&self) -> Login {
        let available = Path::new(self.executable).is_file();
        Login {
            available,
            authenticated: available
                && self
                    .run(&["auth", "status", "--hostname", "github.com"], 10)
                    .is_some(),
        }
    }
    fn current(&self) -> Option<Value> {
        if self.branch.is_empty() {
            return None;
        }
        let raw = self.run(
            &[
                "pr",
                "view",
                "--repo",
                &self.repository,
                "--json",
                "url,state,number,headRefName",
                "--",
                self.branch,
            ],
            30,
        )?;
        let pr: Value = serde_json::from_str(&raw).ok()?;
        (pr["headRefName"] == self.branch).then_some(pr)
    }
    fn query(&self, graphql: &PullQuery) -> Option<Value> {
        let field = format!("query={}", graphql.as_str());
        let raw = self.run(
            &["api", "graphql", "--hostname", "github.com", "-f", &field],
            30,
        )?;
        serde_json::from_str(&raw).ok()
    }
}
impl super::github_pr_preview::Reader for GithubCli<'_> {
    fn fetch(
        &self,
        reference: &super::github_pr_preview::Reference,
    ) -> super::github_pr_preview::Reply {
        let endpoint = reference.api_url();
        let Some(path) = endpoint.strip_prefix("https://api.github.com/") else {
            return Default::default();
        };
        let Ok(done) = crate::utils::git::run_git(
            &["api", "--hostname", "github.com", "--include", path],
            None,
            Some(&self.env),
            Duration::from_secs(10),
            Some(self.executable),
        ) else {
            return Default::default();
        };
        let raw = done.stdout;
        // run_git normalizes line endings. Restore the header boundary for
        // the shared parser without changing the JSON body.
        let Some((head, body)) = raw.split_once("\n\n") else {
            return Default::default();
        };
        let response = format!("{head}\r\n\r\n{body}");
        super::github_pr_preview::PublicGithub::parse(response.as_bytes()).unwrap_or_default()
    }
}
