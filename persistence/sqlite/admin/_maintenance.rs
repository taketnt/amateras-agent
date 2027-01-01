//! Physical maintenance for the Amateras JSON transcript schema.
use super::{
    _base::{facts, fail, sql, validate, AdminFile, ExclusiveLease},
    _doctor::SQLiteRepairGuard,
};
use crate::persistence::{
    core::{admin::*, errors::PersistenceError},
    sqlite::conversation::_store::{
        search::{ensure_search_schema, rebuild_search_index},
        turn_clock::ensure_turn_clock_schema,
    },
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use std::{collections::BTreeSet, io, path::Path};

pub struct MaintenanceLock(Box<dyn ExclusiveLease>);
impl AdminLockHandle for MaintenanceLock {}

fn pages(db: &Connection) -> AdminResult<(u64, u64, u64)> {
    let count = db
        .query_row("PRAGMA page_count", [], |r| r.get(0))
        .map_err(sql)?;
    let size = db
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .map_err(sql)?;
    let free = db
        .query_row("PRAGMA freelist_count", [], |r| r.get(0))
        .map_err(sql)?;
    Ok((count, size, free))
}

fn fts(db: &Connection) -> AdminResult<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='conversation_search_fts')",[],|r|r.get(0)).map_err(sql)
}

fn vacuum_pages(db: &Connection) -> AdminResult<usize> {
    let finding: String = db
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(sql)?;
    if finding != "ok" {
        return Err(PersistenceError::CorruptStoreError(finding));
    }
    let optimized = fts(db)?;
    if optimized {
        db.execute(
            "INSERT INTO conversation_search_fts(conversation_search_fts) VALUES('optimize')",
            [],
        )
        .map_err(sql)?;
    }
    // Durable cursors use hidden rowids. Only vacuum when SQLite has an explicit
    // INTEGER PRIMARY KEY alias or there are no message identities to invalidate.
    let safe: bool = db
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM messages) OR
        (SELECT count(*) FROM pragma_table_info('messages') WHERE pk>0)=1 AND
        EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE pk=1 AND upper(type)='INTEGER')",
            [],
            |r| r.get(0),
        )
        .map_err(sql)?;
    if !safe {
        return Err(fail("VACUUM could renumber stored transcript rowids"));
    }
    db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
        .map_err(sql)?;
    db.execute_batch("VACUUM").map_err(sql)?;
    db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .map_err(sql)?;
    Ok(if optimized { 1 } else { 0 })
}

fn verify_identity(path: &Path, expected: Option<(u64, u64)>) -> AdminResult<()> {
    if let Some(pair) = expected {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let m = path.symlink_metadata().map_err(super::_base::io_error)?;
            if m.is_file() && (m.dev(), m.ino()) == pair {
                return Ok(());
            }
        }
        #[cfg(not(unix))]
        let _ = (path, pair);
        return Err(PersistenceError::StoreReplaced(
            "file identity changed or unavailable".into(),
        ));
    }
    Ok(())
}

impl AdminFile {
    pub fn logical_size_bytes(&self) -> AdminResult<Option<u64>> {
        if !self.path().is_file() {
            return Ok(None);
        }
        let (count, size, _) = pages(&self.reader()?)?;
        Ok(count.checked_mul(size))
    }
    pub fn freelist_ratio(&self) -> AdminResult<Option<f64>> {
        if !self.path().is_file() {
            return Ok(None);
        }
        let (count, _, free) = pages(&self.reader()?)?;
        Ok(Some(if count == 0 {
            0.0
        } else {
            free as f64 / count as f64
        }))
    }
    pub fn vacuum_blockers(&self) -> AdminResult<Vec<Holder>> {
        self.host()?.holders(self.path())
    }
    pub fn try_acquire_auto_maintenance_lock(&self) -> AdminResult<Option<MaintenanceLock>> {
        self.require_writable("maintenance")?;
        match self.host()?.exclusive(self.path()) {
            Ok(lease) => Ok(Some(MaintenanceLock(lease))),
            Err(PersistenceError::StoreContention { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub fn release_auto_maintenance_lock(&self, handle: MaintenanceLock) -> AdminResult<()> {
        drop(handle.0);
        Ok(())
    }
    fn maintenance(&self) -> AdminResult<MaintenanceLock> {
        let lock = self
            .try_acquire_auto_maintenance_lock()?
            .ok_or_else(|| PersistenceError::contention("maintenance in progress"))?;
        if !self.vacuum_blockers()?.is_empty() {
            return Err(PersistenceError::contention("live database holders"));
        }
        Ok(lock)
    }
    pub fn vacuum(&mut self) -> AdminResult<usize> {
        let _lock = self.maintenance()?;
        vacuum_pages(&self.writer("vacuum")?)
    }
    pub fn fts_optimize_available(&self) -> AdminResult<bool> {
        fts(&self.reader()?)
    }
    pub fn fts_rebuild_interrupted(&self) -> AdminResult<bool> {
        let db = self.reader()?;
        db.query_row("SELECT EXISTS(SELECT 1 FROM state_meta WHERE key IN ('fts_rebuild_high_water','amateras.fts.rebuilding'))",[],|r|r.get(0)).map_err(sql)
    }
    pub fn fts_layout_drift(&self) -> AdminResult<Vec<String>> {
        let db = self.reader()?;
        let mut drift = Vec::new();
        if fts(&db)? {
            let mut q = db
                .prepare(
                    "SELECT name FROM pragma_table_info('conversation_search_fts') ORDER BY cid",
                )
                .map_err(sql)?;
            let cols = q
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(sql)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sql)?;
            if cols != ["content", "tool_name", "tool_calls"] {
                drift.push("conversation_search_fts".into());
            }
        }
        Ok(drift)
    }
    pub fn fts_storage_notice(&self) -> AdminResult<Facts> {
        let raw: Option<String> = self
            .reader()?
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name='conversation_search_fts'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        Ok(facts(
            json!({"drift":self.fts_layout_drift()?,"legacy_inline":raw.is_some_and(|s|!s.contains("content=")),
            "interrupted":self.fts_rebuild_interrupted()?}),
        ))
    }
    pub fn rebuild_fts_indexes(
        &mut self,
        restart: bool,
        expected: Option<(u64, u64)>,
        mut notify: Progress<'_>,
    ) -> AdminResult<Facts> {
        let _lock = self.maintenance()?;
        verify_identity(self.path(), expected)?;
        let db = self.writer("rebuild search index")?;
        verify_identity(self.path(), expected)?;
        let needed = restart
            || !fts(&db)?
            || self.fts_rebuild_interrupted()?
            || super::super::conversation::_store::search::fts_rebuild_status(&db)
                .map_err(sql)?
                .is_some();
        if !needed {
            return Ok(facts(json!({"ok":true,"rebuilt":false})));
        }
        db.execute(
            "INSERT OR REPLACE INTO state_meta(key,value) VALUES('amateras.fts.rebuilding','1')",
            [],
        )
        .map_err(sql)?;
        if let Some(cb) = notify.as_mut() {
            cb(&facts(json!({"phase":"rebuild"})));
        }
        verify_identity(self.path(), expected)?;
        let rows = rebuild_search_index(&db).map_err(sql)?;
        db.execute(
            "DELETE FROM state_meta WHERE key='amateras.fts.rebuilding'",
            [],
        )
        .map_err(sql)?;
        let done = facts(json!({"ok":true,"rebuilt":true,"rows":rows,"vacuumed":false}));
        if let Some(cb) = notify.as_mut() {
            cb(&done);
        }
        Ok(done)
    }
    pub fn optimize_fts_storage(
        &mut self,
        mut notify: Progress<'_>,
        vacuum: bool,
    ) -> AdminResult<Facts> {
        let _lock = self.maintenance()?;
        let db = self.writer("optimize search")?;
        if !fts(&db)? {
            return Ok(facts(json!({"ok":false,"reason":"fts_unavailable"})));
        }
        if let Some(cb) = notify.as_mut() {
            cb(&facts(json!({"phase":"optimize"})));
        }
        if vacuum {
            vacuum_pages(&db)?;
        } else {
            db.execute(
                "INSERT INTO conversation_search_fts(conversation_search_fts) VALUES('optimize')",
                [],
            )
            .map_err(sql)?;
        }
        let done = facts(json!({"ok":true,"vacuumed":vacuum}));
        if let Some(cb) = notify.as_mut() {
            cb(&done);
        }
        Ok(done)
    }
    pub fn schema_drift_reason(&self) -> AdminResult<Option<String>> {
        let db = self.reader()?;
        validate(&db)?;
        for (table, columns) in [
            (
                "sessions",
                &[
                    "id",
                    "revision",
                    "phase",
                    "row_count",
                    "todos",
                    "runtime_generation",
                    "runtime_revision",
                ][..],
            ),
            ("messages", &["session_id", "seq", "body"][..]),
            ("state_meta", &["key", "value"][..]),
        ] {
            for column in columns {
                let ok: bool = db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
                        [table, *column],
                        |r| r.get(0),
                    )
                    .map_err(sql)?;
                if !ok {
                    return Ok(Some(format!("missing {table}.{column}")));
                }
            }
        }
        Ok(None)
    }
    pub fn repair_schema(&mut self, backup: bool) -> AdminResult<Facts> {
        let _lock = self.maintenance()?;
        let snapshot = if backup {
            Some(self.preflight_backup()?)
        } else {
            None
        };
        let mut db = self.writer("repair schema")?;
        let tx = db.transaction().map_err(sql)?;
        ensure_turn_clock_schema(&tx).map_err(sql)?;
        ensure_search_schema(&tx).map_err(sql)?;
        tx.commit().map_err(sql)?;
        let drift = self.schema_drift_reason()?;
        Ok(facts(
            json!({"ok":drift.is_none(),"backup":snapshot,"drift":drift}),
        ))
    }
    pub fn repair_declarative_schema(&mut self, backup: bool) -> AdminResult<Facts> {
        self.repair_schema(backup)
    }
    pub fn reconcile_drift_for_browse(&mut self) -> AdminResult<bool> {
        if self.schema_drift_reason()?.is_none() {
            return Ok(false);
        }
        Ok(self
            .repair_schema(true)?
            .get("ok")
            .and_then(serde_json::Value::as_bool)
            == Some(true))
    }
}

impl StoreAdmin for AdminFile {
    type Lock = MaintenanceLock;
    type Guard<'a>
        = SQLiteRepairGuard
    where
        Self: 'a;
    fn stats(&self) -> AdminResult<Facts> {
        AdminFile::stats(self)
    }
    fn holder_count(&self) -> AdminResult<Option<usize>> {
        AdminFile::holder_count(self)
    }
    fn deleted_sidecar_holders(&self) -> AdminResult<Vec<Holder>> {
        AdminFile::deleted_sidecar_holders(self)
    }
    fn foreign_holders(&self) -> AdminResult<Vec<Holder>> {
        AdminFile::foreign_holders(self)
    }
    fn held_refusal(&self, command: &str, force_hint: Option<&str>) -> AdminResult<Option<String>> {
        AdminFile::held_refusal(self, command, force_hint)
    }
    fn live_writer_holds(&self) -> AdminResult<bool> {
        AdminFile::live_writer_holds(self)
    }
    fn opens_cleanly(&self) -> AdminResult<Option<HealthReason>> {
        AdminFile::opens_cleanly(self)
    }
    fn has_structural_damage(&self) -> AdminResult<bool> {
        AdminFile::has_structural_damage(self)
    }
    fn exclusive_repair_guard(&mut self) -> AdminResult<Self::Guard<'_>> {
        AdminFile::exclusive_repair_guard(self)
    }
    fn write_health_reason(&self, should_fix: bool) -> AdminResult<Option<HealthReason>> {
        AdminFile::write_health_reason(self, should_fix)
    }
    fn integrity_check(&self, deadline_s: Option<f64>) -> AdminResult<String> {
        AdminFile::integrity_check(self, deadline_s)
    }
    fn integrity_findings(&self, options: IntegrityOptions) -> AdminResult<Vec<String>> {
        AdminFile::integrity_findings(self, options)
    }
    fn journal_mode(&self) -> AdminResult<Option<String>> {
        AdminFile::journal_mode(self)
    }
    fn set_journal_mode(&mut self, mode: &str, force: bool) -> AdminResult<(String, String)> {
        AdminFile::set_journal_mode(self, mode, force)
    }
    fn repair_schema(&mut self, backup: bool) -> AdminResult<Facts> {
        AdminFile::repair_schema(self, backup)
    }
    fn schema_drift_reason(&self) -> AdminResult<Option<String>> {
        AdminFile::schema_drift_reason(self)
    }
    fn repair_declarative_schema(&mut self, backup: bool) -> AdminResult<Facts> {
        AdminFile::repair_declarative_schema(self, backup)
    }
    fn reconcile_drift_for_browse(&mut self) -> AdminResult<bool> {
        AdminFile::reconcile_drift_for_browse(self)
    }
    fn fts_optimize_available(&self) -> AdminResult<bool> {
        AdminFile::fts_optimize_available(self)
    }
    fn optimize_fts_storage(
        &mut self,
        progress_cb: Progress<'_>,
        vacuum: bool,
    ) -> AdminResult<Facts> {
        AdminFile::optimize_fts_storage(self, progress_cb, vacuum)
    }
    fn fts_rebuild_interrupted(&self) -> AdminResult<bool> {
        AdminFile::fts_rebuild_interrupted(self)
    }
    fn rebuild_fts_indexes(
        &mut self,
        restart: bool,
        expected_identity: Option<(u64, u64)>,
        progress_cb: Progress<'_>,
    ) -> AdminResult<Facts> {
        AdminFile::rebuild_fts_indexes(self, restart, expected_identity, progress_cb)
    }
    fn fts_layout_drift(&self) -> AdminResult<Vec<String>> {
        AdminFile::fts_layout_drift(self)
    }
    fn fts_storage_notice(&self) -> AdminResult<Facts> {
        AdminFile::fts_storage_notice(self)
    }
    fn vacuum(&mut self) -> AdminResult<usize> {
        AdminFile::vacuum(self)
    }
    fn freelist_ratio(&self) -> AdminResult<Option<f64>> {
        AdminFile::freelist_ratio(self)
    }
    fn logical_size_bytes(&self) -> AdminResult<Option<u64>> {
        AdminFile::logical_size_bytes(self)
    }
    fn vacuum_blockers(&self) -> AdminResult<Vec<Holder>> {
        AdminFile::vacuum_blockers(self)
    }
    fn try_acquire_auto_maintenance_lock(&self) -> AdminResult<Option<Self::Lock>> {
        AdminFile::try_acquire_auto_maintenance_lock(self)
    }
    fn release_auto_maintenance_lock(&self, handle: Self::Lock) -> AdminResult<()> {
        AdminFile::release_auto_maintenance_lock(self, handle)
    }
    fn backup_to(&self, dst: &Path, timeout_seconds: f64) -> AdminResult<bool> {
        AdminFile::backup_to(self, dst, timeout_seconds)
    }
    fn preflight_backup(&self) -> AdminResult<Facts> {
        AdminFile::preflight_backup(self)
    }
    fn verify_file(path: &Path, max_bytes: u64) -> AdminResult<Facts> {
        AdminFile::verify_file(path, max_bytes)
    }
    fn restore_from(
        &mut self,
        snapshot: &Path,
        before_publish: Option<&mut dyn FnMut() -> AdminResult<()>>,
    ) -> AdminResult<bool> {
        AdminFile::restore_from(self, snapshot, before_publish)
    }
    fn restore_epoch_floor(&self) -> io::Result<u64> {
        AdminFile::restore_epoch_floor(self)
    }
    fn session_row_counts(&self) -> AdminResult<Option<(u64, u64)>> {
        AdminFile::session_row_counts(self)
    }
    fn session_row_count(&self) -> AdminResult<u64> {
        AdminFile::session_row_count(self)
    }
    fn recover_transcripts(
        source: &Path,
        output: &Path,
        options: RecoveryOptions<'_>,
        progress_cb: Progress<'_>,
    ) -> Result<Facts, SessionRecoveryError> {
        super::_recovery::recover_session_database(source, output, options, progress_cb)
    }
    fn has_runtime_ledger_rows(path: &Path) -> AdminResult<bool> {
        AdminFile::has_runtime_ledger_rows(path)
    }
    fn has_runtime_ledger_table(path: &Path) -> AdminResult<bool> {
        AdminFile::has_runtime_ledger_table(path)
    }
    fn schema_version_of(path: &Path, timeout_s: f64) -> AdminResult<Option<i64>> {
        AdminFile::schema_version_of(path, timeout_s)
    }
    fn table_names_of(path: &Path, timeout_s: f64) -> AdminResult<BTreeSet<String>> {
        AdminFile::table_names_of(path, timeout_s)
    }
    fn state_compat_facts(path: &Path, timeout_s: f64) -> AdminResult<Facts> {
        AdminFile::state_compat_facts(path, timeout_s)
    }
    fn change_stamp(&self) -> AdminResult<Option<u64>> {
        AdminFile::change_stamp(self)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct TeardownProgress {
        table: String => "",
        table_index: i64 => 0,
        table_count: i64 => 0,
        total: i64 => 0,
        drained: i64 => 0,
        counted: bool => true,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        ok,
    }
}

crate::native::inputs::required! {
    Status {
        indexed,
        total,
    }
}

crate::native::inputs::checks! {
    Result {
        has_ok ["ok"] truthy,
    }
}
