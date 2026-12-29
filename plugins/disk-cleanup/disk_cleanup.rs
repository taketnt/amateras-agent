//! Profile-scoped cleanup inspection. This module has no filesystem mutation API.
use crate::cron::jobs_time::{parse_aware, utc_iso};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

pub const ALLOWED_CATEGORIES: [&str; 7] = [
    "temp",
    "test",
    "research",
    "download",
    "chrome-profile",
    "cron-output",
    "other",
];
pub const LARGE_FILE_BYTES: u64 = 500 * 1024 * 1024;
pub fn fmt_size(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if n < 1024.0 {
            return format!("{n:.1} {unit}");
        }
        n /= 1024.0;
    }
    format!("{n:.1} PB")
}
#[derive(Clone, PartialEq, Eq)]
pub struct Scope {
    home: PathBuf,
    tmp: PathBuf,
}
impl Scope {
    /// Accept only trusted canonical profile and system temp roots.
    pub fn new(home: PathBuf, tmp: PathBuf) -> Option<Self> {
        if !absolute(&home)
            || home.parent().is_none()
            || !(tmp == Path::new("/tmp") || tmp == Path::new("/private/tmp"))
            || home == tmp
        {
            return None;
        }
        Some(Self { home, tmp })
    }
    pub fn state_file(&self) -> PathBuf {
        self.home.join("disk-cleanup/tracked.json")
    }
    fn relative<'a>(&self, p: &'a Path) -> Option<&'a Path> {
        if !absolute(p) || p == self.home.as_path() {
            return None;
        }
        if let Ok(r) = p.strip_prefix(&self.home) {
            return Some(r);
        }
        let r = p.strip_prefix(&self.tmp).ok()?;
        if r.iter().next()?.to_str()?.starts_with("amateras-") {
            Some(r)
        } else {
            None
        }
    }
    pub fn is_safe_path(&self, p: &Path) -> bool {
        let Some(rel) = self.relative(p) else {
            return false;
        };
        let parts: Vec<_> = rel
            .iter()
            .filter_map(|x| x.to_str())
            .map(str::to_ascii_lowercase)
            .collect();
        let parts: Vec<_> = parts.iter().map(String::as_str).collect();
        let Some(&top) = parts.first() else {
            return false;
        };
        if parts.iter().any(|x| {
            matches!(
                *x,
                ".git"
                    | "node_modules"
                    | "venv"
                    | ".venv"
                    | "site-packages"
                    | "__pycache__"
                    | ".env"
                    | "auth.json"
                    | "config.yaml"
                    | ".ssh"
                    | ".worktrees"
            )
        }) {
            return false;
        }
        !matches!(
            top,
            "disk-cleanup"
                | "logs"
                | "memories"
                | "sessions"
                | "skills"
                | "plugins"
                | "user.md"
                | "memory.md"
                | "soul.md"
                | "amateras-agent"
                | "patches"
                | "projects"
                | "skins"
                | "themes"
                | "contributors"
                | "profiles"
                | "backups"
                | "optional-skills"
                | "workspace"
                | "plans"
                | "home"
                | "kanban"
                | "secrets"
                | "credentials"
        ) && (!matches!(top, "cron" | "cronjobs") || parts.len() >= 3 && parts[1] == "output")
    }
    pub fn guess_category(&self, path: &Path) -> Option<&'static str> {
        if !self.is_safe_path(path) {
            return None;
        }
        match self
            .relative(path)?
            .iter()
            .next()?
            .to_str()?
            .to_ascii_lowercase()
            .as_str()
        {
            "cron" | "cronjobs" => return Some("cron-output"),
            "cache" => return Some("temp"),
            _ => {}
        }
        let name = path.file_name()?.to_str()?;
        (name.starts_with("test_")
            || name.starts_with("tmp_")
            || [".test.py", ".test.js", ".test.ts", ".test.md"]
                .iter()
                .any(|s| name.ends_with(*s)))
        .then_some("test")
    }
}
fn absolute(p: &Path) -> bool {
    p.is_absolute()
        && p.to_str().is_some_and(|s| !s.chars().any(char::is_control))
        && !p
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFacts {
    pub canonical: PathBuf,
    pub identity: String,
    pub bytes: u64,
    pub git_owned: bool,
    pub symlink_or_hardlink: bool,
    pub owned_by_profile: bool,
    pub kind: Kind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    EmptyDirectory,
    Other,
}
pub trait Inspect {
    /// Local metadata only. Include replacement and modification generation in identity.
    /// Unknown ownership, Git status or path traversal must return Err.
    fn inspect(&self, path: &Path) -> Result<Option<FileFacts>, &'static str>;
}
fn checked(scope: &Scope, host: &impl Inspect, path: &Path) -> Option<FileFacts> {
    if !scope.is_safe_path(path) {
        return None;
    }
    let f = host.inspect(path).ok()??;
    if f.canonical != path
        || f.identity.is_empty()
        || f.git_owned
        || f.symlink_or_hardlink
        || !f.owned_by_profile
        || f.kind == Kind::Other
    {
        return None;
    }
    if f.kind == Kind::EmptyDirectory {
        let rel = path.strip_prefix(&scope.home).ok()?;
        if matches!(
            rel.iter().next()?.to_str()?.to_ascii_lowercase().as_str(),
            "cron" | "cronjobs" | "cache"
        ) {
            return None;
        }
    }
    Some(f)
}
#[derive(Clone, PartialEq, Eq)]
struct Record {
    category: String,
    timestamp: i64,
    identity: String,
    size: u64,
}
pub struct Tracker {
    pub(crate) scope: Scope,
    records: BTreeMap<PathBuf, Record>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub facts: FileFacts,
    pub category: String,
    pub timestamp: i64,
    pub review: &'static str,
}
pub trait Approval {
    /// Verify a single-use approval bound to the profile, path, category and identity.
    fn consume(&mut self, scope: &Scope, candidate: &Candidate) -> bool;
}
impl Tracker {
    pub fn new(scope: Scope) -> Self {
        Self {
            scope,
            records: BTreeMap::new(),
        }
    }
    pub fn track(&mut self, host: &impl Inspect, path: &Path, category: &str, now: i64) -> bool {
        if now < 0 || self.records.contains_key(path) {
            return false;
        }
        let Some(f) = checked(&self.scope, host, path) else {
            return false;
        };
        let cat = if ALLOWED_CATEGORIES.contains(&category) {
            category
        } else {
            "other"
        };
        if matches!(cat, "cron-output" | "test") && self.scope.guess_category(path) != Some(cat) {
            return false;
        }
        self.records.insert(
            path.to_owned(),
            Record {
                category: cat.into(),
                timestamp: now,
                identity: f.identity,
                size: f.bytes,
            },
        );
        true
    }
    pub fn forget(&mut self, path: &Path) -> bool {
        self.records.remove(path).is_some()
    }
    /// Persist this snapshot atomically in the profile's state file under a host lock.
    pub fn save_tracked(&self) -> Value {
        Value::Array(self.records.iter().map(|(path,r)|json!({"path":path,"timestamp":utc_iso(r.timestamp as f64),"category":r.category,"size":r.size,"identity":r.identity})).collect())
    }
    pub fn load_tracked(scope: Scope, primary: &str, backup: Option<&str>) -> Option<Self> {
        let parse =
            |s: &str| serde_json::from_str::<Vec<Value>>(s.trim_start_matches('\u{feff}')).ok();
        let rows = parse(primary).or_else(|| backup.and_then(parse))?;
        let mut state = Self::new(scope);
        for row in rows {
            let Some(path) = row["path"].as_str().map(PathBuf::from) else {
                continue;
            };
            let Some(ts) = row["timestamp"].as_str().and_then(parse_aware) else {
                continue;
            };
            let Some(cat) = row["category"]
                .as_str()
                .filter(|s| ALLOWED_CATEGORIES.contains(s))
            else {
                continue;
            };
            if !state.scope.is_safe_path(&path) || ts < 0.0 {
                continue;
            }
            state.records.entry(path).or_insert(Record {
                category: cat.into(),
                timestamp: ts as i64,
                size: row["size"].as_u64().unwrap_or(0),
                identity: row["identity"].as_str().unwrap_or("").to_owned(),
            });
        }
        Some(state)
    }
    pub fn dry_run(&self, host: &impl Inspect, now: i64) -> Vec<Candidate> {
        let mut rows: Vec<_> = self.records.iter().collect();
        rows.sort_by_key(|(_, r)| std::cmp::Reverse(r.timestamp));
        let mut research = 0;
        let mut pending = Vec::new();
        for (path, r) in rows {
            let Some(f) = checked(&self.scope, host, path) else {
                continue;
            };
            if now < r.timestamp || r.identity != f.identity || f.bytes != r.size {
                continue;
            }
            let category = r.category.as_str();
            if matches!(category, "cron-output" | "test")
                && self.scope.guess_category(path) != Some(category)
            {
                continue;
            }
            let days = (now - r.timestamp) / 86400;
            if category == "research" {
                research += 1;
                if research <= 10 {
                    continue;
                }
            }
            let review = match category {
                _ if f.bytes > LARGE_FILE_BYTES => "large",
                "test" => "quick",
                "temp" if days > 7 => "quick",
                "cron-output" if days > 14 => "quick",
                "research" if days > 30 => "research",
                "chrome-profile" if days > 14 => "chrome",
                _ => continue,
            };
            pending.push(Candidate {
                facts: f,
                category: category.to_owned(),
                timestamp: r.timestamp,
                review,
            });
        }
        pending
    }
    pub fn quick(&self, host: &impl Inspect, now: i64) -> Vec<Candidate> {
        self.dry_run(host, now)
            .into_iter()
            .filter(|c| c.review == "quick")
            .collect()
    }
    /// Approval does not perform deletion. A host must revalidate atomically at use.
    pub fn confirm(
        &self,
        host: &impl Inspect,
        now: i64,
        item: &Candidate,
        gate: &mut impl Approval,
    ) -> bool {
        self.dry_run(host, now).contains(item)
            && gate.consume(&self.scope, item)
            && checked(&self.scope, host, &item.facts.canonical).as_ref() == Some(&item.facts)
    }
    pub fn status(&self, host: &impl Inspect) -> Value {
        let mut categories = BTreeMap::<String, (usize, u64)>::new();
        let mut sizes = Vec::new();
        for (path, r) in &self.records {
            if let Some(f) = checked(&self.scope, host, path) {
                let c = categories.entry(r.category.clone()).or_default();
                c.0 += 1;
                c.1 = c.1.saturating_add(f.bytes);
                sizes.push((path, f.bytes, &r.category));
            }
        }
        sizes.sort_by_key(|r| std::cmp::Reverse(r.1));
        sizes.truncate(10);
        let mut out = json!({"categories":{},"top10":sizes});
        for (category, (count, size)) in categories {
            out["categories"][category] = json!({"count":count,"size":size});
        }
        out
    }
}
