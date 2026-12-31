//! Contracts for a single store's physical maintenance and cross-profile repairs.
use super::errors::PersistenceError;
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, io,
    path::Path,
};

pub const PHYSICAL_ADMIN: &str = "physical_admin";
pub const WRITE_PROBE_SKIPPED: &str = "state.db write-health probe skipped: store is held by a live writer and larger than 1 GB (run 'amateras doctor --fix' to probe it)";
pub const BROWSE_RECONCILE_BUDGET_S: f64 = 3.0;
pub const BROWSE_RECONCILE_PURPOSE: &str = "browse_schema_reconcile";
pub const BACKUP_TIMEOUT_S: f64 = 10.0;
pub const VERIFY_MAX_BYTES: u64 = 2 << 30;
pub const COMPAT_TIMEOUT_S: f64 = 5.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminUnsupported {
    pub capability: &'static str,
    pub backend_kind: String,
}
impl AdminUnsupported {
    pub fn new(backend_kind: impl Into<String>) -> Self {
        Self {
            capability: PHYSICAL_ADMIN,
            backend_kind: backend_kind.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthCheckUnavailable(pub String);

/// An unavailable probe must not trigger repair or be counted as healthy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealthReason {
    Unavailable(HealthCheckUnavailable),
    Failed(String),
    Skipped,
}
impl HealthReason {
    pub fn message(&self) -> &str {
        match self {
            Self::Unavailable(e) => &e.0,
            Self::Failed(reason) => reason,
            Self::Skipped => WRITE_PROBE_SKIPPED,
        }
    }
}

#[derive(Debug)]
pub enum SessionRecoveryError {
    Safety(String),
    Source(String),
    Other(String),
    Io(io::Error),
}
impl From<io::Error> for SessionRecoveryError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
impl fmt::Display for SessionRecoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Safety(s) | Self::Source(s) | Self::Other(s) => f.write_str(s),
            Self::Io(e) => fmt::Display::fmt(e, f),
        }
    }
}
impl std::error::Error for SessionRecoveryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Io(e) = self {
            Some(e)
        } else {
            None
        }
    }
}

pub type Facts = Map<String, Value>;
pub type AdminResult<T> = Result<T, PersistenceError>;
pub type Progress<'a> = Option<&'a mut dyn FnMut(&Facts)>;
pub type Holder = (u32, String);
pub type RoutingRow = (String, String, String, f64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveOutcome {
    Present,
    Imported,
}
impl MoveOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Imported => "imported",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryOptions<'a> {
    pub inspect_only: bool,
    pub work_dir: Option<&'a Path>,
    pub chunk_size: usize,
    pub allow_partial: bool,
}
impl Default for RecoveryOptions<'_> {
    fn default() -> Self {
        Self {
            inspect_only: false,
            work_dir: None,
            chunk_size: 1000,
            allow_partial: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IntegrityOptions {
    pub deadline_s: Option<f64>,
    pub limit: usize,
    pub quick: bool,
}
impl Default for IntegrityOptions {
    fn default() -> Self {
        Self {
            deadline_s: None,
            limit: 100,
            quick: true,
        }
    }
}

pub trait AdminLockHandle {}
/// Dropping this guard must end exclusive access, including during error returns.
pub trait RepairGuard {
    fn wal_checkpoint_passive(&mut self) -> AdminResult<()>;
}

pub trait StoreAdmin {
    type Lock: AdminLockHandle;
    type Guard<'a>: RepairGuard
    where
        Self: 'a;
    fn stats(&self) -> AdminResult<Facts>;
    fn holder_count(&self) -> AdminResult<Option<usize>>;
    fn deleted_sidecar_holders(&self) -> AdminResult<Vec<Holder>>;
    fn foreign_holders(&self) -> AdminResult<Vec<Holder>>;
    fn held_refusal(&self, command: &str, force_hint: Option<&str>) -> AdminResult<Option<String>>;
    fn live_writer_holds(&self) -> AdminResult<bool>;
    fn opens_cleanly(&self) -> AdminResult<Option<HealthReason>>;
    fn has_structural_damage(&self) -> AdminResult<bool>;
    fn exclusive_repair_guard(&mut self) -> AdminResult<Self::Guard<'_>>;
    /// Roll back test writes. Use a snapshot under a live writer, skipping files
    /// larger than 1 GB unless should_fix is true.
    fn write_health_reason(&self, should_fix: bool) -> AdminResult<Option<HealthReason>>;
    fn integrity_check(&self, deadline_s: Option<f64>) -> AdminResult<String>;
    fn integrity_findings(&self, options: IntegrityOptions) -> AdminResult<Vec<String>>;
    fn journal_mode(&self) -> AdminResult<Option<String>>;
    /// Force waives an incomplete scan only. A known holder always prevents a switch.
    fn set_journal_mode(&mut self, mode: &str, force: bool) -> AdminResult<(String, String)>;
    fn repair_schema(&mut self, backup: bool) -> AdminResult<Facts>;
    fn schema_drift_reason(&self) -> AdminResult<Option<String>>;
    fn repair_declarative_schema(&mut self, backup: bool) -> AdminResult<Facts>;
    fn reconcile_drift_for_browse(&mut self) -> AdminResult<bool>;
    fn fts_optimize_available(&self) -> AdminResult<bool>;
    /// Invoke progress only between transactions.
    fn optimize_fts_storage(
        &mut self,
        progress_cb: Progress<'_>,
        vacuum: bool,
    ) -> AdminResult<Facts>;
    fn fts_rebuild_interrupted(&self) -> AdminResult<bool>;
    /// Reject a changed (device, inode). A false restart resumes saved progress.
    fn rebuild_fts_indexes(
        &mut self,
        restart: bool,
        expected_identity: Option<(u64, u64)>,
        progress_cb: Progress<'_>,
    ) -> AdminResult<Facts>;
    fn fts_layout_drift(&self) -> AdminResult<Vec<String>>;
    fn fts_storage_notice(&self) -> AdminResult<Facts>;
    fn vacuum(&mut self) -> AdminResult<usize>;
    fn freelist_ratio(&self) -> AdminResult<Option<f64>>;
    fn logical_size_bytes(&self) -> AdminResult<Option<u64>>;
    fn vacuum_blockers(&self) -> AdminResult<Vec<Holder>>;
    fn try_acquire_auto_maintenance_lock(&self) -> AdminResult<Option<Self::Lock>>;
    fn release_auto_maintenance_lock(&self, handle: Self::Lock) -> AdminResult<()>;
    fn backup_to(&self, dst: &Path, timeout_seconds: f64) -> AdminResult<bool>;
    /// Keep the two newest snapshots. Never prune an earlier backup on failure.
    fn preflight_backup(&self) -> AdminResult<Facts>;
    fn verify_file(path: &Path, max_bytes: u64) -> AdminResult<Facts>;
    /// Call once under writer exclusion before changing any page. Abort on error.
    fn restore_from(
        &mut self,
        snapshot: &Path,
        before_publish: Option<&mut dyn FnMut() -> AdminResult<()>>,
    ) -> AdminResult<bool>;
    fn restore_epoch_floor(&self) -> io::Result<u64>;
    fn session_row_counts(&self) -> AdminResult<Option<(u64, u64)>>;
    fn session_row_count(&self) -> AdminResult<u64>;
    /// Read a snapshot of source. Never overwrite an existing destination.
    /// Inspection must not write output.
    fn recover_transcripts(
        source: &Path,
        output: &Path,
        options: RecoveryOptions<'_>,
        progress_cb: Progress<'_>,
    ) -> Result<Facts, SessionRecoveryError>;
    fn has_runtime_ledger_rows(path: &Path) -> AdminResult<bool>;
    fn has_runtime_ledger_table(path: &Path) -> AdminResult<bool>;
    fn schema_version_of(path: &Path, timeout_s: f64) -> AdminResult<Option<i64>>;
    fn table_names_of(path: &Path, timeout_s: f64) -> AdminResult<BTreeSet<String>>;
    fn state_compat_facts(path: &Path, timeout_s: f64) -> AdminResult<Facts>;
    fn change_stamp(&self) -> AdminResult<Option<u64>>;
}

pub trait ProfileRepairAdmin {
    fn find_crossed_profile_sessions(
        &self,
        owner: &str,
    ) -> AdminResult<BTreeMap<String, Vec<Facts>>>;
    fn list_gateway_routing_rows(&self) -> AdminResult<Vec<Facts>>;
    fn gateway_routing_row(&self, scope: &str, keys: &[String]) -> AdminResult<Option<Facts>>;
    fn stale_legacy_receipt_ids(&self, profile: &str) -> AdminResult<Vec<String>>;
    fn count_messages_all(&self, session_id: &str) -> AdminResult<u64>;
    fn relabel_sessions_to_key_profile(&mut self, ids: &[String]) -> AdminResult<u64>;
    fn sever_crossed_parents(&mut self, ids: &[String]) -> AdminResult<u64>;
    fn export_session_for_move(&self, session_id: &str) -> AdminResult<Option<Facts>>;
    fn import_moved_session(
        &mut self,
        payload: &Facts,
        profile_name: &str,
    ) -> AdminResult<MoveOutcome>;
    fn delete_moved_session(&mut self, session_id: &str) -> AdminResult<bool>;
    fn rekey_legacy_main_sessions(&mut self, ids: &[String], profile: &str) -> AdminResult<u64>;
    fn delete_gateway_routing_rows(&mut self, rows: &[(String, String)]) -> AdminResult<u64>;
    fn insert_gateway_routing_rows_if_absent(&mut self, rows: &[RoutingRow]) -> AdminResult<u64>;
    fn key_profiles_for_chat(&self, platform: &str, chat_id: &str)
        -> AdminResult<BTreeSet<String>>;
}

crate::native::failure::named! {
    @ SessionRecoveryError: ["RuntimeError", "Exception"],
    SessionRecoverySafetyError: ["SessionRecoveryError", "RuntimeError", "Exception"],
    SessionRecoverySourceError: ["SessionRecoveryError", "RuntimeError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_protect_the_source_and_require_full_recovery() {
        let recovery = RecoveryOptions::default();
        assert!(!recovery.allow_partial && !recovery.inspect_only);
        assert!(recovery.work_dir.is_none());
        assert_eq!(recovery.chunk_size, 1000);
        let options = IntegrityOptions::default();
        assert!(options.quick);
        assert_eq!(options.limit, 100);
        assert_eq!(VERIFY_MAX_BYTES, 2_147_483_648);
    }
    #[test]
    fn skipped_and_unavailable_do_not_imply_damage() {
        let reason = HealthReason::Unavailable(HealthCheckUnavailable("probe failed".into()));
        assert_ne!(reason, HealthReason::Failed(reason.message().into()));
        assert_eq!(HealthReason::Skipped.message(), WRITE_PROBE_SKIPPED);
        assert_eq!(AdminUnsupported::new("remote").capability, PHYSICAL_ADMIN);
    }
}
