//! Explicit maintenance only. No startup hook or scheduler invokes this module.
use crate::persistence::housekeeping::{
    maintenance::SessionMaintenance,
    state_meta::{MetaKey, StateMetaRepository},
};
use serde_json::Value;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repair {
    GhostSessions,
    OrphanedCompression,
}

impl Repair {
    fn key(self) -> &'static str {
        match self {
            Self::GhostSessions => "ghost_session_prune_v1",
            Self::OrphanedCompression => "orphaned_compression_finalize_v1",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct PruneOptions {
    pub retention_days: u64,
    pub min_interval_hours: u64,
    pub min_vacuum_interval_days: u64,
    pub vacuum: bool,
    pub sessions_dir: PathBuf,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Repair(Repair),
    Archive { idle_days: f64, interval_hours: u64 },
    Prune(PruneOptions),
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Denied,
    Repaired(Repair, usize),
    Refused(Repair),
    ArchiveChecked,
    PruneChecked,
    Stopped(&'static str),
}

pub trait MaintenanceHost {
    /// The host owns the profile lock, interval checks and database authorization.
    fn permitted(&self, action: &Action) -> bool;
    fn latched(&self, key: &str) -> Result<bool>;
    fn latch(&mut self, key: &str) -> Result<()>;
    fn repair(&mut self, repair: Repair, sessions_dir: &Path) -> Result<usize>;
    fn maybe_auto_archive(&mut self, idle_days: f64, interval_hours: u64) -> Result<()>;
    fn maybe_auto_prune_and_vacuum(&mut self, options: &PruneOptions) -> Result<()>;
}

pub fn read_latch(meta: &impl StateMetaRepository, key: &str) -> Result<bool> {
    meta.get(MetaKey::new(key)?)
        .map(|v| v.is_some_and(|s| !s.is_empty()))
        .map_err(|_| "maintenance metadata unavailable")
}

pub fn write_latch(meta: &mut impl StateMetaRepository, key: &str) -> Result<()> {
    meta.set(MetaKey::new(key)?, "1")
        .map_err(|_| "maintenance metadata update failed")
}

pub fn prune_ghost_sessions(store: &mut impl SessionMaintenance, root: &Path) -> Result<usize> {
    store
        .prune_empty_ghost_sessions(root.to_str().ok_or("invalid session path")?)
        .map(|ids| ids.len())
        .map_err(|_| "ghost repair refused")
}

fn integer(cfg: &Value, key: &str, default: u64) -> Result<u64> {
    let Some(raw) = cfg.get(key) else {
        return Ok(default);
    };
    raw.as_u64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .ok_or("invalid maintenance interval")
}

fn run(
    host: &mut dyn MaintenanceHost,
    home: &Path,
    cfg: &Value,
    events: &mut Vec<Outcome>,
) -> Result<()> {
    if !home.is_absolute() {
        return Err("absolute profile home required");
    }
    let sessions_dir = home.join("sessions");
    for repair in [Repair::GhostSessions, Repair::OrphanedCompression] {
        if host.latched(repair.key())? {
            continue;
        }
        if !host.permitted(&Action::Repair(repair)) {
            events.push(Outcome::Denied);
            continue;
        }
        let result = host.repair(repair, &sessions_dir);
        // A store refusal is shown once. An unauthorized repair never runs
        // and is not recorded as an attempted repair.
        host.latch(repair.key())?;
        match result {
            Ok(0) => {}
            Ok(count) => events.push(Outcome::Repaired(repair, count)),
            Err(_) => events.push(Outcome::Refused(repair)),
        }
    }
    if cfg["auto_archive"] == true {
        let idle_days = match cfg.get("auto_archive_days") {
            None => 3.0,
            Some(v) => v
                .as_f64()
                .or_else(|| v.as_str()?.trim().parse().ok())
                .filter(|days| days.is_finite() && *days >= 0.0)
                .ok_or("invalid auto-archive days")?,
        };
        let interval_hours = integer(cfg, "min_interval_hours", 24)?;
        if host.permitted(&Action::Archive {
            idle_days,
            interval_hours,
        }) {
            host.maybe_auto_archive(idle_days, interval_hours)?;
            events.push(Outcome::ArchiveChecked);
        } else {
            events.push(Outcome::Denied);
        }
    }
    if cfg["auto_prune"] == true {
        let vacuum = match cfg.get("vacuum_after_prune") {
            None => true,
            Some(raw) => raw.as_bool().ok_or("invalid vacuum setting")?,
        };
        let action = Action::Prune(PruneOptions {
            retention_days: integer(cfg, "retention_days", 90)?,
            min_interval_hours: integer(cfg, "min_interval_hours", 24)?,
            min_vacuum_interval_days: integer(cfg, "min_vacuum_interval_days", 30)?,
            vacuum,
            sessions_dir,
        });
        if host.permitted(&action) {
            if let Action::Prune(options) = action {
                host.maybe_auto_prune_and_vacuum(&options)?;
                events.push(Outcome::PruneChecked);
            }
        } else {
            events.push(Outcome::Denied);
        }
    }
    Ok(())
}

pub fn run_state_db_auto_maintenance(
    host: Option<&mut dyn MaintenanceHost>,
    home: &Path,
    config: &Value,
) -> Vec<Outcome> {
    let mut events = vec![];
    if let Some(host) = host {
        if let Err(reason) = run(host, home, &config["sessions"], &mut events) {
            events.push(Outcome::Stopped(reason));
        }
    }
    events
}

crate::hermes_cli::config::readers! {
    Cfg {
        auto_archive => false,
        auto_archive_days => 3,
        min_interval_hours => 24,
        auto_prune => false,
        retention_days => 90,
        min_vacuum_interval_days => 30,
        vacuum_after_prune => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeSet;

    #[derive(Default)]
    struct Host {
        permitted: bool,
        keys: BTreeSet<String>,
    }

    impl MaintenanceHost for Host {
        fn permitted(&self, _: &Action) -> bool {
            self.permitted
        }
        fn latched(&self, key: &str) -> Result<bool> {
            Ok(self.keys.contains(key))
        }
        fn latch(&mut self, key: &str) -> Result<()> {
            self.keys.insert(key.into());
            Ok(())
        }
        fn repair(&mut self, repair: Repair, root: &Path) -> Result<usize> {
            assert!(root.ends_with("sessions"));
            match repair {
                Repair::GhostSessions => Err("busy"),
                Repair::OrphanedCompression => Ok(1),
            }
        }
        fn maybe_auto_archive(&mut self, days: f64, hours: u64) -> Result<()> {
            assert_eq!((days, hours), (3.0, 24));
            Ok(())
        }
        fn maybe_auto_prune_and_vacuum(&mut self, opts: &PruneOptions) -> Result<()> {
            assert_eq!(opts.retention_days, 90);
            assert_eq!(opts.min_vacuum_interval_days, 30);
            assert!(!opts.vacuum);
            Ok(())
        }
    }

    #[test]
    fn denied_repairs_do_not_latch_and_refused_repairs_latch_once() {
        let home = std::env::temp_dir();
        let mut host = Host::default();
        let mut cfg = json!({"sessions":{"auto_archive":true}});
        let denied = run_state_db_auto_maintenance(Some(&mut host), &home, &cfg);
        assert_eq!(denied.len(), 3);
        assert!(host.keys.is_empty());
        host.permitted = true;
        let first = run_state_db_auto_maintenance(Some(&mut host), &home, &cfg);
        assert_eq!(
            first,
            [
                Outcome::Refused(Repair::GhostSessions),
                Outcome::Repaired(Repair::OrphanedCompression, 1),
                Outcome::ArchiveChecked
            ]
        );
        cfg["sessions"]["auto_prune"] = json!(true);
        cfg["sessions"]["vacuum_after_prune"] = json!(false);
        let second = run_state_db_auto_maintenance(Some(&mut host), &home, &cfg);
        assert_eq!(second, [Outcome::ArchiveChecked, Outcome::PruneChecked]);
    }
}
