//! Read-only idle probes. A failed read must never count as an empty store.
use crate::utils::unchanged_empty::UnchangedEmpty;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Duration,
};

pub fn store_files(home: &Path) -> [PathBuf; 2] {
    let mut db = home.join("state.db");
    if db.is_symlink() {
        db = db.canonicalize().unwrap_or(db);
    }
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    [db, wal.into()]
}

pub(super) fn open(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(2))?;
    Ok(db)
}

fn active_ids(home: &Path, prefix: &str) -> Option<HashSet<String>> {
    let db = open(&store_files(home)[0]).ok()?;
    let mut stmt = db
        .prepare("SELECT key,value FROM state_meta WHERE key GLOB ?")
        .ok()?;
    let mut rows = stmt.query([format!("{prefix}*")]).ok()?;
    let mut ids = HashSet::new();
    while let Some(row) = rows.next().ok()? {
        let key: String = row.get(0).ok()?;
        let data: String = row.get(1).ok()?;
        let value: Value = serde_json::from_str(&data).ok()?;
        match value["status"].as_str()? {
            "active" => {
                ids.insert(key.strip_prefix(prefix)?.to_owned());
            }
            "paused" | "cleared" => {}
            _ => return None,
        }
    }
    Some(ids)
}
pub fn profile_active_heartbeat_ids(home: &Path) -> Option<HashSet<String>> {
    active_ids(home, "heartbeat:")
}
pub fn profile_has_active_heartbeat(home: &Path) -> bool {
    profile_active_heartbeat_ids(home).is_none_or(|ids| !ids.is_empty())
}
pub fn profile_has_active_loop(home: &Path) -> bool {
    active_ids(home, "loop:").is_none_or(|ids| !ids.is_empty())
}
pub fn profile_has_pending_handoff(home: &Path) -> bool {
    open(&store_files(home)[0])
        .and_then(|db| {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE handoff_state='pending')",
                [],
                |r| r.get(0),
            )
        })
        .unwrap_or(true)
}

#[derive(Default)]
pub struct WatchedStores(UnchangedEmpty<(String, PathBuf)>);
impl WatchedStores {
    pub fn watched_heartbeat_ids(&mut self, home: &Path) -> Option<HashSet<String>> {
        let mut ids = Some(HashSet::new());
        self.0
            .has_work(
                ("heartbeat".into(), home.to_owned()),
                store_files(home),
                || {
                    ids = profile_active_heartbeat_ids(home);
                    Ok::<_, ()>(ids.as_ref().is_none_or(|set| !set.is_empty()))
                },
            )
            .ok()?;
        ids
    }
    pub fn scopes_with_work(
        &mut self,
        scopes: Vec<(String, Option<PathBuf>)>,
        offload: bool,
        gate_name: &str,
        gate: impl Fn(&Path) -> bool,
    ) -> Vec<(String, Option<PathBuf>)> {
        if !offload {
            return scopes;
        }
        scopes
            .into_iter()
            .filter(|(_, home)| {
                home.as_ref().is_none_or(|p| {
                    self.0
                        .has_work(
                            (format!("scope:{gate_name}"), p.clone()),
                            store_files(p),
                            || Ok::<_, ()>(gate(p)),
                        )
                        .unwrap_or(true)
                })
            })
            .collect()
    }
}

pub fn repository_has_pending_handoff(
    repo: &impl crate::persistence::authority::coordination::CoordinationRepository,
) -> bool {
    repo.has_pending_handoffs().unwrap_or(true)
}
