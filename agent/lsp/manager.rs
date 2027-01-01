use super::{
    client::Client, deferred::Deferred, edit_check::EditChecks, eventlog::Announcements, workspace,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
pub type Key = (String, PathBuf);
pub struct Service {
    pub checks: EditChecks,
    pub deferred: Deferred,
    pub announcements: Announcements,
    trusted: Vec<PathBuf>,
    excluded: Vec<PathBuf>,
    idle: Duration,
    retry: Duration,
    live: HashMap<Key, (Instant, Client)>,
    broken: HashMap<Key, Instant>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    NoWorkspace,
    Excluded,
    Untrusted,
    Broken,
}
impl Service {
    pub fn new(
        trusted: &[PathBuf],
        excluded: &[PathBuf],
        idle: Option<Duration>,
        retry: Duration,
    ) -> std::io::Result<Self> {
        let roots = |paths: &[PathBuf]| {
            paths
                .iter()
                .map(|p| p.canonicalize())
                .collect::<std::io::Result<Vec<_>>>()
        };
        Ok(Self {
            trusted: roots(trusted)?,
            excluded: roots(excluded)?,
            idle: idle
                .unwrap_or(Duration::from_secs(600))
                .max(Duration::from_secs(30)),
            retry,
            live: HashMap::new(),
            broken: HashMap::new(),
            checks: EditChecks::default(),
            deferred: Deferred::default(),
            announcements: Announcements::default(),
        })
    }
    pub fn client_for(
        &mut self,
        server: &str,
        root: &Path,
        now: Instant,
    ) -> Result<&mut Client, Denied> {
        let root = root.canonicalize().map_err(|_| Denied::NoWorkspace)?;
        if !root.is_dir() || workspace::find_git_worktree(&root).is_none() {
            return Err(Denied::NoWorkspace);
        }
        if workspace::is_shared_root(&root) || self.excluded.iter().any(|r| root.starts_with(r)) {
            return Err(Denied::Excluded);
        }
        if !workspace::is_trusted_workspace(&root, &self.trusted, &Default::default()) {
            return Err(Denied::Untrusted);
        }
        let key = (server.to_string(), root);
        if self
            .broken
            .get(&key)
            .is_some_and(|t| self.retry.is_zero() || now.saturating_duration_since(*t) < self.retry)
        {
            return Err(Denied::Broken);
        }
        self.broken.remove(&key);
        let live = self
            .live
            .entry(key)
            .or_insert_with(|| (now, Client::default()));
        live.0 = now;
        Ok(&mut live.1)
    }
    pub fn mark_broken(&mut self, key: Key, now: Instant) {
        self.live.remove(&key);
        self.broken.insert(key, now);
    }
    fn detach(&mut self, select: impl Fn(&Path, Instant) -> bool) -> Vec<(Key, serde_json::Value)> {
        let mut out = vec![];
        self.live.retain(|k, (last, client)| {
            if select(&k.1, *last) {
                out.push((k.clone(), client.shutdown()));
                false
            } else {
                true
            }
        });
        out
    }
    pub fn reap(&mut self, now: Instant) -> Vec<(Key, serde_json::Value)> {
        let idle = self.idle;
        self.detach(|_, t| now.saturating_duration_since(t) >= idle)
    }
    pub fn release_workspace(&mut self, path: &Path) -> Vec<(Key, serde_json::Value)> {
        self.detach(|p, _| p.starts_with(path))
    }
    pub fn shutdown(&mut self) -> Vec<(Key, serde_json::Value)> {
        self.broken.clear();
        self.detach(|_, _| true)
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        lsp,
    }
    LspCfg {
        servers,
        enabled,
        wait_mode => "document",
        install_strategy => "manual",
        broken_retry_seconds,
        warmup_timeout,
        exclude_roots,
        trusted_workspaces,
    }
}

pub const DEFAULT_IDLE_TIMEOUT: usize = 600;
pub const MIN_IDLE_TIMEOUT: usize = 30;

crate::native::inputs::fields! {
    @module runtime_inputs;
    LspCfg {
        servers || {},
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        lsp,
    }
    LspCfg {
        broken_retry_seconds,
        enabled,
        exclude_roots,
        install_strategy => "manual",
        trusted_workspaces,
        wait_mode => "document",
        warmup_timeout,
    }
}

crate::native::inputs::checks! {
    LspCfg {
        enabled_is_true ["enabled"] eq => true,
    }
}
