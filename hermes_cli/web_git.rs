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
