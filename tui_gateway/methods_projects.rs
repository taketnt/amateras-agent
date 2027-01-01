//! Profile-bound SQLite RPC handler. The host supplies authorized rows and
//! explicitly decides whether this connection may modify project settings.
use super::{
    contracts::{base::Spec, projects_pets::wire::ProjectTreeSession, registry},
    method_ctx::Handler,
    project_tree,
};
use crate::{
    gateway::{
        session_contract::AuthorityRefusal,
        session_controls::{denied, invalid, text, AuthorityConnection, ControlResult},
    },
    hermes_cli::projects_db as db,
};
use rusqlite::Connection;
use serde_json::{json, Value};
pub struct Projects<'a> {
    db: &'a mut Connection,
    subject: String,
    profile: String,
    cwd: String,
    writable: bool,
    sessions: Vec<Value>,
    policy: Option<DiscoveryPolicy>,
}
fn storage<T>(r: rusqlite::Result<T>) -> ControlResult<T> {
    r.map_err(|_| AuthorityRefusal::new("project_error"))
}
impl<'a> Projects<'a> {
    pub fn new(
        db: &'a mut Connection,
        subject: &str,
        cwd: &str,
        writable: bool,
    ) -> ControlResult<Self> {
        if subject.trim().is_empty() {
            return Err(denied());
        }
        let profile = storage(db::profile(db))?;
        Ok(Self {
            db,
            profile,
            subject: subject.into(),
            cwd: cwd.into(),
            writable,
            sessions: vec![],
            policy: None,
        })
    }
    /// Rows are supplied by the authenticated history store, never by an RPC.
    pub fn replace_sessions(&mut self, mut rows: Vec<Value>) -> ControlResult<()> {
        for row in &mut rows {
            ProjectTreeSession::MODEL
                .check(row)
                .map_err(|_| invalid())?;
            if row["profile"].as_str().is_some_and(|p| p != self.profile) {
                return Err(denied());
            }
            text(&row["id"])?;
            row["profile"] = json!(self.profile)
        }
        self.sessions = rows;
        Ok(())
    }
    fn list(&self) -> ControlResult {
        Ok(
            json!({"projects":storage(db::list_projects(self.db,true))?,"active_id":storage(db::get_active_id(self.db))?}),
        )
    }
    fn find(&self, key: &str) -> ControlResult {
        storage(db::lookup(self.db, key))?.ok_or_else(|| AuthorityRefusal::new("no_such_project"))
    }
    fn repos(&self) -> ControlResult {
        repo_payload(self.cached()?, &self.sessions, self.policy.as_ref())
    }
    fn execute(&mut self, method: &str, p: &Value) -> ControlResult {
        match method {
            "projects.list" => return self.list(),
            "projects.tree" | "projects.project_sessions" => {
                return project_tree::build_with_repos(
                    &storage(db::list_projects(self.db, false))?,
                    storage(db::get_active_id(self.db))?,
                    &self.sessions,
                    &self.cached()?,
                    p,
                    |path, git| {
                        self.policy
                            .as_ref()
                            .is_none_or(|policy| policy.workspace(Path::new(path), git))
                    },
                )
            }
            "projects.for_cwd" => {
                let cwd = p["cwd"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&self.cwd);
                return Ok(
                    json!({"cwd":cwd,"project":storage(db::project_for_path(self.db,cwd,false))?}),
                );
            }
            "projects.discover_repos" | "projects.record_repos" if self.policy.is_some() => {
                return self.refresh(p, method == "projects.record_repos")
            }
            "projects.discover_repos" => {
                if p["scan"] == true {
                    return Err(AuthorityRefusal::new("scan_unavailable"));
                }
                return self.repos();
            }
            "projects.record_repos" => {
                if !p["discovery_policy"].is_null()
                    || storage(db::get_discovery_policy_key(self.db))?.is_some()
                {
                    return Err(denied());
                }
                let rows = p["repos"]
                    .as_array()
                    .ok_or_else(invalid)?
                    .iter()
                    .map(|v| {
                        let path = if v.is_string() {
                            text(v)?
                        } else {
                            text(&v["root"])?
                        };
                        if !std::path::Path::new(path).is_absolute()
                            || std::path::Path::new(path).parent().is_none()
                        {
                            return Err(invalid());
                        }
                        Ok((path.to_owned(), v["label"].as_str().map(str::to_owned)))
                    })
                    .collect::<ControlResult<Vec<_>>>()?;
                storage(db::record_discovered_repos(
                    self.db, &rows, false, None, true,
                ))?;
                let mut result = self.repos()?;
                result["accepted"] = json!(true);
                return Ok(result);
            }
            "projects.create" => {
                let key = storage(db::create_project(self.db, p))?;
                if p["use"] == true {
                    storage(db::set_active(self.db, Some(&key)))?
                }
                return Ok(json!({"project":self.find(&key)?}));
            }
            "projects.set_active" if p["id"].is_null() || p["id"] == "" => {
                storage(db::set_active(self.db, None))?;
                return Ok(json!({"active_id":null}));
            }
            _ => {}
        }
        let project = self.find(text(&p["id"])?)?;
        let key = text(&project["id"])?;
        match method {
            "projects.get" => return Ok(json!({"project":project})),
            "projects.update" => {
                storage(db::update_project(self.db, key, p))?;
            }
            "projects.add_folder" => {
                storage(db::add_folder(
                    self.db,
                    key,
                    text(&p["path"])?,
                    p["label"].as_str(),
                    p["is_primary"] == true,
                ))?;
            }
            "projects.remove_folder" => {
                storage(db::remove_folder(self.db, key, text(&p["path"])?))?;
            }
            "projects.set_primary" => {
                storage(db::set_primary(self.db, key, text(&p["path"])?))?;
            }
            "projects.set_active" => {
                storage(db::set_active(self.db, Some(key)))?;
                return Ok(json!({"active_id":key}));
            }
            "projects.set_agents" => {
                let names = p["agents"]
                    .as_array()
                    .ok_or_else(invalid)?
                    .iter()
                    .map(|v| text(v).map(str::to_owned))
                    .collect::<ControlResult<Vec<_>>>()?;
                return Ok(json!({"project":storage(db::set_project_agents(self.db,key,&names))?}));
            }
            "projects.archive" => {
                storage(if p["restore"] == true {
                    db::restore_project(self.db, key)
                } else {
                    db::archive_project(self.db, key)
                })?;
                return self.list();
            }
            "projects.delete" => {
                storage(db::delete_project(self.db, key))?;
                return self.list();
            }
            _ => return Err(AuthorityRefusal::new("unknown_method")),
        }
        Ok(json!({"project":self.find(key)?}))
    }
}
impl Handler for Projects<'_> {
    fn owns(&self, _: &AuthorityConnection, _: &str) -> bool {
        false
    }
    fn accepts(&self, actor: &AuthorityConnection, method: &str) -> bool {
        actor.subject() == self.subject
            && actor.profile() == self.profile
            && method.starts_with("projects.")
            && registry::v1(method).is_some()
    }
    fn call(&mut self, actor: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        if !self.accepts(actor, method) {
            return Err(denied());
        }
        registry::v1(method)
            .ok_or_else(invalid)?
            .check_input(p)
            .map_err(|_| invalid())?;
        let read =
            !(method == "projects.discover_repos" && self.policy.is_some() && p["scan"] == true)
                && matches!(
                    method,
                    "projects.tree"
                        | "projects.project_sessions"
                        | "projects.list"
                        | "projects.get"
                        | "projects.for_cwd"
                        | "projects.discover_repos"
                );
        actor.authorize(
            if read {
                "session:read"
            } else {
                "session:control"
            },
            p,
        )?;
        if !read
            && (!self.writable
                || (!actor.host_scoped()
                    && (!p["agents"].is_null() || method == "projects.set_agents")))
        {
            return Err(denied());
        }
        self.execute(method, p)
    }
}

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};
const MAX_REPOS: usize = 500;
const MAX_ENTRIES: usize = 50_000;

#[derive(Clone, Debug)]
pub struct DiscoveryPolicy {
    home: PathBuf,
    state: PathBuf,
    enabled: bool,
    roots: Vec<PathBuf>,
    excludes: Vec<PathBuf>,
    wire: Value,
    key: String,
}
type RepoRows = Vec<(String, Option<String>)>;

fn normalized(raw: &str, home: &Path) -> ControlResult<PathBuf> {
    if raw.chars().any(char::is_control) || raw.len() > 4096 {
        return Err(invalid());
    }
    let value = match raw {
        "~" => home.to_owned(),
        _ if raw.starts_with("~/") => home.join(raw[2..].trim_start_matches('/')),
        _ => home.join(raw),
    };
    let mut out = PathBuf::new();
    for part in value.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            _ => out.push(part),
        }
    }
    if !out.is_absolute() {
        return Err(invalid());
    }
    Ok(out)
}
fn paths(cfg: &Value, key: &str, home: &Path) -> ControlResult<(Vec<String>, Vec<PathBuf>)> {
    let raw = cfg.get(key).unwrap_or(&cfg[format!("repo_scan_{key}")]);
    let mut words = Vec::new();
    let mut unique = BTreeSet::new();
    if let Some(values) = raw.as_array() {
        if values.len() > 512 {
            return Err(invalid());
        }
        for word in values
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            words.push(word.to_owned());
            unique.insert(normalized(word, home)?);
        }
    } else if !raw.is_null() {
        return Err(invalid());
    }
    Ok((words, unique.into_iter().collect()))
}

impl DiscoveryPolicy {
    /// The home and application state directory must be supplied by the
    /// host. Incoming policy objects are only compared, never used to walk.
    pub fn new(home: &Path, state: &Path, desktop: &Value) -> ControlResult<Self> {
        if !home.is_absolute() || !state.is_absolute() || !desktop.is_object() {
            return Err(invalid());
        }
        let home = normalized(home.to_str().ok_or_else(invalid)?, home)?;
        let state = normalized(state.to_str().ok_or_else(invalid)?, &home)?;
        let enabled = match desktop
            .get("enabled")
            .unwrap_or(&desktop["repo_scan_enabled"])
        {
            Value::Bool(v) => *v,
            Value::Null => true,
            _ => return Err(invalid()),
        };
        let (names, roots) = paths(desktop, "roots", &home)?;
        let (skip, excludes) = paths(desktop, "exclude_paths", &home)?;
        let wire = json!({"enabled":enabled,"roots":names,"exclude_paths":skip});
        let canonical = json!({"enabled":enabled,"exclude_paths":excludes,"roots":roots});
        // Keep the ASCII escapes used by the existing policy metadata.
        let mut key = String::new();
        for c in canonical.to_string().chars() {
            if c as u32 >= 127 {
                use std::fmt::Write;
                for unit in c.encode_utf16(&mut [0u16; 2]) {
                    let _ = write!(&mut key, "\\u{unit:04x}");
                }
            } else {
                key.push(c);
            }
        }
        Ok(Self {
            home,
            state,
            enabled,
            roots,
            excludes,
            wire,
            key,
        })
    }
    fn standard(&self) -> bool {
        self.enabled && self.roots.is_empty() && self.excludes.is_empty()
    }
    fn matches(&self, incoming: &Value) -> ControlResult<bool> {
        if incoming.is_null() {
            return Ok(self.standard());
        }
        Ok(Self::new(&self.home, &self.state, incoming)?.key == self.key)
    }
    fn excluded(&self, path: &Path) -> bool {
        path.starts_with(&self.state) || self.excludes.iter().any(|d| path.starts_with(d))
    }
    fn workspace(&self, path: &Path, git: bool) -> bool {
        path.is_absolute()
            && path.parent().is_some()
            && path != self.home
            && self.home.parent() != Some(path)
            && path != Path::new("/Users")
            && path != Path::new("/home")
            && path != self.state
            && (!git || !path.starts_with(&self.state))
    }
    fn accepts(&self, path: &Path) -> bool {
        self.workspace(path, true)
            && !self.excluded(path)
            && (self.roots.is_empty() || self.roots.iter().any(|r| path.starts_with(r)))
    }
    fn scan(&self) -> (RepoRows, bool) {
        let mut stack = self.roots.clone();
        let mut seen = BTreeSet::new();
        let mut pairs = Vec::new();
        let mut complete = true;
        let mut remaining = MAX_ENTRIES;
        let start = Instant::now();
        while let Some(dir) = stack.pop() {
            if self.excluded(&dir) || !seen.insert(dir.clone()) {
                continue;
            }
            if start.elapsed() >= Duration::from_secs(2) {
                return (pairs, false);
            }
            if dir.parent().is_none() || dir.is_symlink() || !dir.is_dir() {
                complete = false;
                continue;
            }
            if dir
                .join(".git")
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir())
            {
                if self.accepts(&dir) {
                    let Some(root) = dir.to_str() else {
                        complete = false;
                        continue;
                    };
                    pairs.push((root.to_owned(), None));
                    if pairs.len() >= MAX_REPOS {
                        return (pairs, false);
                    }
                }
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                complete = false;
                continue;
            };
            for entry in entries {
                if remaining == 0 || start.elapsed() >= Duration::from_secs(2) {
                    return (pairs, false);
                }
                remaining -= 1;
                let Ok(entry) = entry else {
                    complete = false;
                    continue;
                };
                let name = entry.file_name();
                if name.as_encoded_bytes().starts_with(b".")
                    || name == "node_modules"
                    || self.excluded(&entry.path())
                {
                    continue;
                }
                match entry.file_type() {
                    Ok(t) if t.is_dir() => stack.push(entry.path()),
                    Ok(_) => {}
                    Err(_) => complete = false,
                }
            }
        }
        (pairs, complete && !self.roots.is_empty())
    }
}

impl Projects<'_> {
    pub fn with_discovery(mut self, policy: DiscoveryPolicy) -> Self {
        self.policy = Some(policy);
        self
    }
    fn cached(&self) -> ControlResult<Vec<Value>> {
        cached_repos(self.db, self.policy.as_ref())
    }
    fn refresh(&mut self, p: &Value, record: bool) -> ControlResult {
        let policy = self.policy.as_ref().ok_or_else(denied)?;
        let scan = !record && p["scan"] == true && policy.enabled;
        if (scan || record) && !self.writable {
            return Err(denied());
        }
        let accepted = record && policy.enabled && policy.matches(&p["discovery_policy"])?;
        let mut rows = BTreeMap::new();
        if accepted {
            let incoming = p["repos"].as_array().ok_or_else(invalid)?;
            if incoming.len() > MAX_REPOS {
                return Err(invalid());
            }
            for item in incoming {
                let root = if item.is_string() {
                    text(item)?
                } else {
                    text(&item["root"])?
                };
                if !Path::new(root).is_absolute() {
                    return Err(invalid());
                }
                let path = normalized(root, &policy.home)?;
                if !policy.accepts(&path) {
                    return Err(denied());
                }
                let label = item["label"].as_str();
                if label.is_some_and(|s| s.chars().any(char::is_control) || s.len() > 512) {
                    return Err(invalid());
                }
                rows.insert(
                    path.to_str().ok_or_else(invalid)?.to_owned(),
                    label.map(str::to_owned),
                );
            }
        }
        if self.writable {
            storage(db::reconcile_discovered_repos_policy(
                self.db,
                &policy.key,
                policy.standard(),
            ))?;
            if accepted {
                storage(db::record_discovered_repos(
                    self.db,
                    &rows.into_iter().collect::<Vec<_>>(),
                    true,
                    Some(&policy.key),
                    true,
                ))?;
            } else if scan {
                let (pairs, complete) = policy.scan();
                if complete || !pairs.is_empty() {
                    storage(db::record_discovered_repos(
                        self.db,
                        &pairs,
                        complete,
                        Some(&policy.key),
                        true,
                    ))?;
                }
            }
        }
        let mut result = self.repos()?;
        result["discovery_policy"] = policy.wire.clone();
        if record {
            result["accepted"] = json!(accepted);
        }
        Ok(result)
    }
}

/// Attach a single profile's project database without replacing the
/// conversation, preference or tool handlers for this connection.
pub struct WithProjects<'a, H> {
    projects: Projects<'a>,
    host: &'a mut H,
}
impl<'a> Projects<'a> {
    pub fn mount<H: Handler>(self, host: &'a mut H) -> WithProjects<'a, H> {
        WithProjects {
            projects: self,
            host,
        }
    }
}
impl<H: Handler> Handler for WithProjects<'_, H> {
    fn owns(&self, actor: &AuthorityConnection, sid: &str) -> bool {
        self.host.owns(actor, sid)
    }
    fn owner(&self, actor: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.host.owner(actor, sid)
    }
    fn accepts(&self, actor: &AuthorityConnection, method: &str) -> bool {
        if method.starts_with("projects.") {
            self.projects.accepts(actor, method)
        } else {
            self.host.accepts(actor, method)
        }
    }
    fn call(&mut self, actor: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        if method.starts_with("projects.") {
            self.projects.call(actor, method, p)
        } else {
            self.host.call(actor, method, p)
        }
    }
    fn profile_preference(
        &mut self,
        actor: &AuthorityConnection,
        method: &str,
        p: &Value,
    ) -> ControlResult {
        self.host.profile_preference(actor, method, p)
    }
    fn next_outgoing(
        &mut self,
        actor: &AuthorityConnection,
    ) -> Option<super::method_ctx::Outgoing> {
        self.host.next_outgoing(actor)
    }
    fn activity(&mut self, actor: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(actor, p)
    }
    fn answer(&mut self, actor: &AuthorityConnection, answer: super::server_requests::Answer) {
        self.host.answer(actor, answer)
    }
}

fn repo_payload(
    cached: Vec<Value>,
    sessions: &[Value],
    policy: Option<&DiscoveryPolicy>,
) -> ControlResult {
    let mut by_root = BTreeMap::new();
    for v in cached {
        let root = text(&v["root"])?;
        by_root.insert(
            root.to_owned(),
            json!({"root":root,"label":v["label"],"sessions":0,"last_active":0.0}),
        );
    }
    let mut seen = BTreeSet::new();
    for row in sessions {
        let Some(root) = row["git_repo_root"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        if policy.is_some_and(|p| !p.workspace(Path::new(root), true))
            || !seen.insert(text(&row["id"])?)
        {
            continue;
        }
        let entry=by_root.entry(root.to_owned()).or_insert_with(||json!({"root":root,"label":Path::new(root).file_name().and_then(|s|s.to_str()).unwrap_or(root),"sessions":0,"last_active":0.0}));
        entry["sessions"] = json!(entry["sessions"].as_u64().unwrap_or_default() + 1);
        entry["last_active"] = json!(entry["last_active"]
            .as_f64()
            .unwrap_or_default()
            .max(super::project_tree_paging::timestamp(row)));
    }
    let mut repos = by_root.into_values().collect::<Vec<_>>();
    repos.sort_by(|a, b| {
        super::project_tree_paging::timestamp(b)
            .total_cmp(&super::project_tree_paging::timestamp(a))
    });
    Ok(json!({"repos":repos}))
}
fn cached_repos(db: &Connection, policy: Option<&DiscoveryPolicy>) -> ControlResult<Vec<Value>> {
    if let Some(policy) = policy {
        let current = storage(db::get_discovery_policy_key(db))?;
        if !policy.enabled
            || !current
                .as_deref()
                .map_or_else(|| policy.standard(), |k| k == policy.key)
        {
            return Ok(vec![]);
        }
    }
    let mut rows = storage(db::list_discovered_repos(db))?;
    if let Some(policy) = policy {
        rows.retain(|r| {
            r["root"]
                .as_str()
                .is_some_and(|s| policy.accepts(Path::new(s)))
        });
    }
    Ok(rows)
}

impl DiscoveryPolicy {
    pub(crate) fn home_dir(&self) -> &Path {
        &self.home
    }
    pub(crate) fn scan_enabled(&self) -> bool {
        self.enabled
    }
    /// Use the same discovery rules as projects.discover_repos, without
    /// replacing persistent entries from a read-only dashboard request.
    pub(crate) fn chat_repos(
        &self,
        db: &Connection,
        sessions: &[Value],
        scan: bool,
    ) -> ControlResult {
        let mut rows = cached_repos(db, Some(self))?;
        if scan && self.enabled && !self.roots.is_empty() {
            let (fresh, complete) = self.scan();
            if complete {
                rows.clear()
            }
            rows.extend(fresh.into_iter().map(|(root, label)| {
                let name = label
                    .as_deref()
                    .or_else(|| Path::new(&root).file_name()?.to_str())
                    .unwrap_or(&root);
                json!({"root":root,"label":name})
            }));
        }
        Ok(repo_payload(rows, sessions, Some(self))?["repos"].take())
    }
}
