//! Git working-tree probing: repository roots, with linked worktrees folded into
//! the main one. Roots go through a single-flight cache: positive results live as
//! long as the probe, negative ones for 30 seconds so `git init` shows up.
//!
//! Probes run against whatever directory a session sits in, before any trust
//! prompt, so repository-configured programs are disabled.

use crate::utils::git::run_git as spawn_git;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

const GIT_TIMEOUT: Duration = Duration::from_millis(1500);
const WARM_WORKERS: usize = 8;
const NEGATIVE_TTL: Duration = Duration::from_secs(30);
const DEV_NULL: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

const CONFIG_OVERRIDES: [(&str, &str); 14] = [
    ("credential.helper", ""),
    ("core.askPass", ""),
    ("core.fsmonitor", "false"),
    ("core.untrackedCache", "false"),
    ("core.hooksPath", DEV_NULL),
    ("core.pager", "cat"),
    ("core.editor", "true"),
    ("sequence.editor", "true"),
    ("diff.external", ""),
    ("format.pretty", "medium"),
    ("core.alternateRefsCommand", "true"),
    ("color.ui", "false"),
    ("color.diff", "false"),
    ("core.sshCommand", "ssh -o BatchMode=yes"),
];

/// `base` without inherited git configuration or repository location, plus the
/// overrides above. The user's `safe.directory` entries are not replayed, so a
/// repository owned by another user is not probed.
pub fn probe_env(base: impl IntoIterator<Item = (String, String)>) -> BTreeMap<String, String> {
    const LOCATION: [&str; 7] = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
    ];
    let mut env: BTreeMap<String, String> = base
        .into_iter()
        .filter(|(key, _)| !(key.starts_with("GIT_CONFIG_") || LOCATION.contains(&key.as_str())))
        .collect();
    for (key, value) in [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GCM_INTERACTIVE", "Never"),
        ("GIT_CONFIG_GLOBAL", DEV_NULL),
        ("GIT_CONFIG_SYSTEM", DEV_NULL),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_PAGER", "cat"),
        ("PAGER", "cat"),
        ("GIT_EDITOR", "true"),
        ("GIT_NO_LAZY_FETCH", "1"),
    ] {
        env.insert(key.into(), value.into());
    }
    env.insert(
        "GIT_CONFIG_COUNT".into(),
        CONFIG_OVERRIDES.len().to_string(),
    );
    for (index, (key, value)) in CONFIG_OVERRIDES.iter().enumerate() {
        env.insert(format!("GIT_CONFIG_KEY_{index}"), (*key).into());
        env.insert(format!("GIT_CONFIG_VALUE_{index}"), (*value).into());
    }
    env
}

/// `git -C <cwd> <args>`: stripped stdout, or empty on any failure.
pub fn run_git(cwd: &str, args: &[&str]) -> String {
    // Deleted worktrees dominate a long history's directories, so stat first.
    if cwd.is_empty() || !Path::new(cwd).is_dir() {
        return String::new();
    }
    let inherited = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
    let mut argv = vec!["-C", cwd];
    argv.extend_from_slice(args);
    match spawn_git(&argv, None, Some(&probe_env(inherited)), GIT_TIMEOUT, None) {
        Ok(done) if done.status.success() => done.stdout.trim().to_owned(),
        _ => String::new(),
    }
}

pub fn branch(cwd: &str) -> String {
    let name = run_git(cwd, &["branch", "--show-current"]);
    if name.is_empty() {
        run_git(cwd, &["rev-parse", "--short", "HEAD"])
    } else {
        name
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roots {
    pub repo_root: String,
    pub worktree_root: String,
}

#[derive(Default)]
struct State {
    roots: HashMap<String, String>,
    negative: HashMap<String, Instant>,
    inflight: HashSet<String>,
}

impl State {
    fn is_negative(&self, key: &str, now: Instant) -> bool {
        self.negative.get(key).is_some_and(|expiry| *expiry > now)
    }
}

#[derive(Default)]
pub struct GitProbe {
    state: Mutex<State>,
    settled: Condvar,
}

/// Clears the in-flight mark and records the result, even if the probe panics.
struct Leader<'a> {
    probe: &'a GitProbe,
    key: &'a str,
    value: String,
}

impl Drop for Leader<'_> {
    fn drop(&mut self) {
        let mut state = self.probe.lock();
        if self.value.is_empty() {
            state
                .negative
                .insert(self.key.to_owned(), Instant::now() + NEGATIVE_TTL);
        } else {
            state.roots.insert(self.key.to_owned(), self.value.clone());
        }
        state.inflight.remove(self.key);
        self.probe.settled.notify_all();
    }
}

impl GitProbe {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops cached roots after a known mutation, such as an added worktree.
    pub fn invalidate(&self) {
        let mut state = self.lock();
        state.roots.clear();
        state.negative.clear();
    }

    fn cached(&self, key: &str, probe: impl FnOnce() -> String) -> String {
        let mut state = self.lock();
        loop {
            if let Some(hit) = state.roots.get(key) {
                return hit.clone();
            }
            if state.is_negative(key, Instant::now()) {
                return String::new();
            }
            if state.inflight.insert(key.to_owned()) {
                break;
            }
            state = self
                .settled
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(state);
        let mut leader = Leader {
            probe: self,
            key,
            value: String::new(),
        };
        leader.value = probe();
        leader.value.clone()
    }

    /// Top-level root of the checkout containing `cwd`; empty outside a repository.
    pub fn repo_root(&self, cwd: &str) -> String {
        if cwd.is_empty() {
            return String::new();
        }
        self.cached(cwd, || run_git(cwd, &["rev-parse", "--show-toplevel"]))
    }

    /// The main repository root: a linked worktree reports its own top level, so
    /// use the parent of the shared git directory.
    pub fn common_repo_root(&self, cwd: &str) -> String {
        if self.repo_root(cwd).is_empty() {
            return String::new();
        }
        self.cached(&format!("common:{cwd}"), || {
            let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
            let dir = run_git(cwd, &args);
            if !dir.is_empty() {
                let dir = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.into());
                if dir.file_name().is_some_and(|name| name == ".git") {
                    if let Some(parent) = dir.parent() {
                        let parent = parent.to_string_lossy();
                        return parent.replace(std::path::MAIN_SEPARATOR, "/");
                    }
                }
            }
            self.repo_root(cwd)
        })
    }

    /// Both roots, or `None` outside a repository. Equal roots mean the main checkout.
    pub fn resolve(&self, cwd: &str) -> Option<Roots> {
        let worktree_root = self.repo_root(cwd);
        if worktree_root.is_empty() {
            return None;
        }
        let common = self.common_repo_root(cwd);
        Some(Roots {
            repo_root: if common.is_empty() {
                worktree_root.clone()
            } else {
                common
            },
            worktree_root,
        })
    }

    /// Directories whose resolution could still spawn `git`.
    pub fn unsettled(&self, cwds: &[String]) -> Vec<String> {
        let now = Instant::now();
        let state = self.lock();
        cwds.iter()
            .filter(|cwd| {
                let common = format!("common:{cwd}");
                !state.is_negative(cwd, now)
                    && !(state.roots.contains_key(*cwd)
                        && (state.roots.contains_key(&common) || state.is_negative(&common, now)))
            })
            .cloned()
            .collect()
    }

    /// Pre-resolves many directories with at most eight probes at a time.
    pub fn warm_roots<'a>(&self, cwds: impl IntoIterator<Item = &'a str>) {
        let paths: BTreeSet<String> = cwds
            .into_iter()
            .map(|c| c.trim().to_owned())
            .filter(|c| !c.is_empty())
            .collect();
        let pending = self.unsettled(&paths.into_iter().collect::<Vec<_>>());
        for batch in pending.chunks(WARM_WORKERS) {
            thread::scope(|scope| {
                for cwd in batch {
                    scope.spawn(move || self.resolve(cwd));
                }
            });
        }
    }
}
