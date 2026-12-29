//! Budgeted Windows home ACL recovery, restricted to an explicitly pinned local profile.
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub const REPAIR_BUDGET_SECONDS: u64 = 600;
pub const PROGRESS_EVERY: u64 = 10_000;
pub const STARTUP_PATHS: &[&str] = &[
    "",
    "config.yaml",
    ".env",
    "auth.json",
    "state.db",
    "state.db-wal",
    "state.db-shm",
    "gateway.pid",
    "gateway_state.json",
    "gateway.lock",
    "profiles/*/gateway.lock",
    "sessions",
    "sessions/sessions.json",
    "gateway-locks",
    "gateway-locks/*",
    "logs",
    "logs/agent.log",
    "logs/errors.log",
    "logs/gateway.log",
    "cron",
    "cron/jobs.json",
    "memories",
    "memories/*",
    "gateway-service",
    "gateway-service/*",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elevation {
    NotElevated,
    DefaultToken,
    ElevatedSplitToken,
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub granted: u64,
    pub skipped_links: u64,
    pub failed: u64,
    pub essentials_left: u64,
    pub deferred: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    NotNeeded,
    AlreadyDeferred,
    Completed(Counts),
    Deferred(Counts),
}

pub trait RepairHost {
    fn elevation(&self) -> Elevation;
    /// Bind approval to the exact local root, interactive user SID and update.
    fn authorized(&self, home: &Path, id: &str) -> bool;
    fn already_deferred(&self, home: &Path, id: &str) -> Result<bool, String>;
    fn stage(&mut self, message: &str);
    /// Hold the root by handle. Never follow reparse points, junctions or hard
    /// links. Only restore the intended user's access. Include unvisited startup
    /// entries in essentials_left when the budget expires.
    fn grant_tree_user_access(
        &mut self,
        home: &Path,
        first: &[&str],
        deadline: Option<Instant>,
        progress_every: u64,
    ) -> Result<Counts, String>;
    /// Compare the update ID before clearing a deferral belonging to this update.
    fn record_deferred(&mut self, home: &Path, id: &str, deferred: bool) -> Result<(), String>;
}

pub fn repair_windows_home_acl(
    host: &mut impl RepairHost,
    home: &Path,
    update_id: &str,
    budget: Option<Duration>,
) -> Result<Outcome, String> {
    match host.elevation() {
        Elevation::NotElevated | Elevation::DefaultToken => return Ok(Outcome::NotNeeded),
        Elevation::Unknown => return Err("unknown token elevation".into()),
        Elevation::ElevatedSplitToken => (),
    }
    if update_id.is_empty()
        || update_id.len() > 128
        || !update_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        || !home.is_absolute()
        || home.parent().is_none()
        || home
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        || !host.authorized(home, update_id)
    {
        return Err("profile ACL repair not authorized".into());
    }
    if host.already_deferred(home, update_id)? {
        return Ok(Outcome::AlreadyDeferred);
    }
    let budget = budget.unwrap_or(Duration::from_secs(REPAIR_BUDGET_SECONDS));
    let deadline = if budget.is_zero() {
        None
    } else {
        Some(
            Instant::now()
                .checked_add(budget)
                .ok_or("invalid repair budget")?,
        )
    };
    host.stage("Restoring your access to the Amateras folder");
    let counts = host.grant_tree_user_access(home, STARTUP_PATHS, deadline, PROGRESS_EVERY)?;
    if counts.essentials_left > 0 {
        return Err(format!(
            "{} required startup paths still unavailable",
            counts.essentials_left
        ));
    }
    if !counts.deferred && counts.granted == 0 {
        return Err("no profile entries repaired".into());
    }
    host.record_deferred(home, update_id, counts.deferred)?;
    Ok(if counts.deferred {
        Outcome::Deferred(counts)
    } else {
        Outcome::Completed(counts)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        counts: Counts,
        saved: bool,
    }
    impl RepairHost for Fake {
        fn elevation(&self) -> Elevation {
            Elevation::ElevatedSplitToken
        }
        fn authorized(&self, _: &Path, _: &str) -> bool {
            true
        }
        fn already_deferred(&self, _: &Path, _: &str) -> Result<bool, String> {
            Ok(self.saved)
        }
        fn stage(&mut self, _: &str) {}
        fn grant_tree_user_access(
            &mut self,
            _: &Path,
            first: &[&str],
            d: Option<Instant>,
            _: u64,
        ) -> Result<Counts, String> {
            assert!(d.is_some() && first.contains(&"gateway.lock"));
            Ok(self.counts.clone())
        }
        fn record_deferred(&mut self, _: &Path, _: &str, deferred: bool) -> Result<(), String> {
            self.saved = deferred;
            Ok(())
        }
    }

    #[test]
    fn startup_paths_cannot_be_deferred() {
        let mut host = Fake {
            counts: Counts {
                granted: 1,
                deferred: true,
                essentials_left: 1,
                ..Default::default()
            },
            saved: false,
        };
        let path = std::env::temp_dir().join("profile");
        assert!(repair_windows_home_acl(&mut host, &path, "update1", None).is_err());
        assert!(!host.saved);
    }

    #[test]
    fn budget_spent_once() {
        let mut host = Fake {
            counts: Counts {
                granted: 1,
                deferred: true,
                ..Default::default()
            },
            saved: false,
        };
        let path = std::env::temp_dir().join("profile");
        assert!(matches!(
            repair_windows_home_acl(&mut host, &path, "id", None),
            Ok(Outcome::Deferred(_))
        ));
        assert_eq!(
            repair_windows_home_acl(&mut host, &path, "id", None),
            Ok(Outcome::AlreadyDeferred)
        );
    }
}
