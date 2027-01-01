//! All board paths are provided by the authorized profile, never by event payloads.
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Debug)]
pub struct Board {
    pub slug: String,
    pub path: PathBuf,
    pub archived: bool,
}
impl Board {
    pub fn open(&self, write: bool) -> rusqlite::Result<Connection> {
        let flag = if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        let db = Connection::open_with_flags(&self.path, flag)?;
        db.busy_timeout(Duration::from_secs(3))?;
        Ok(db)
    }
}
pub fn boards(list: &[Board]) -> Vec<&Board> {
    let mut seen = HashSet::new();
    list.iter()
        .filter(|b| {
            !b.archived && seen.insert(b.path.canonicalize().unwrap_or_else(|_| b.path.clone()))
        })
        .collect()
}
pub fn integer(raw: &Value) -> Option<i64> {
    raw.as_i64().or_else(|| raw.as_str()?.trim().parse().ok())
}
pub fn cap_int(raw: &Value) -> Option<i64> {
    integer(raw).filter(|v| *v >= 1)
}
pub fn auto_decompose_settings(config: Option<&Value>) -> (bool, i64) {
    let Some(cfg) = config else { return (false, 3) };
    let k = &cfg["kanban"];
    (
        k["auto_decompose"].as_bool().unwrap_or(true),
        integer(&k["auto_decompose_per_tick"])
            .filter(|n| *n != 0)
            .unwrap_or(3)
            .max(1),
    )
}
pub fn gc_retention_days(config: &Value) -> i64 {
    integer(&config["kanban"]["done_sub_retention_days"]).unwrap_or(30)
}
pub const DISPATCH_ENV: &str = "AMATERAS_KANBAN_DISPATCH_IN_GATEWAY";
pub fn dispatch_enabled(config: &Value, env_value: Option<&str>) -> bool {
    !matches!(
        env_value.unwrap_or("").trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    ) && config.is_object()
        && config["kanban"]["dispatch_in_gateway"] != false
}

/// The host applies the OS advisory lock. Dropping the handle releases it.
pub struct SingletonLock {
    _file: File,
}
impl SingletonLock {
    pub fn acquire(
        home: &Path,
        lock: impl FnOnce(&File) -> std::io::Result<bool>,
    ) -> Result<Self, &'static str> {
        let dir = home.join("kanban");
        std::fs::create_dir_all(&dir).map_err(|_| "unavailable")?;
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(dir.join(".dispatcher.lock"))
            .map_err(|_| "unavailable")?;
        if !lock(&file).map_err(|_| "unavailable")? {
            return Err("contended");
        }
        Ok(Self { _file: file })
    }
}
pub fn process_service<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<T>> {
    std::thread::Builder::new()
        .name("kanban-service".into())
        .spawn(job)
}

crate::hermes_cli::config::readers! {
    Cfg {
        kanban => {},
    }
    Kcfg {
        auto_decompose_per_tick => 3,
        auto_decompose => true,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Kcfg {
        auto_decompose => true,
        auto_decompose_per_tick => 3,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        kanban => {},
    }
}
