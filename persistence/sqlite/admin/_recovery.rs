//! Offline transcript recovery. The source is opened read-only and output is published once.
use super::{
    _backup::{copy_pages, Staged},
    _base::{facts, open, sidecar, validate},
};
use crate::persistence::{
    core::admin::{
        Facts, Progress, RecoveryOptions, SessionRecoveryError as Error, BACKUP_TIMEOUT_S,
    },
    sqlite::conversation::sessions::APP_ID,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::Path};

fn source_error(e: impl std::fmt::Debug) -> Error {
    Error::Source(format!("{e:?}"))
}
fn other(e: impl std::fmt::Debug) -> Error {
    Error::Other(format!("{e:?}"))
}
fn vacant(source: &Path, output: &Path) -> Result<(), Error> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let path = sidecar(output, suffix);
        if ["", "-wal", "-shm", "-journal"]
            .iter()
            .any(|s| sidecar(source, s) == path)
        {
            return Err(Error::Safety("recovery paths overlap".into()));
        }
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
            Ok(_) => return Err(Error::Safety("destination or sidecar exists".into())),
        }
    }
    Ok(())
}
fn inspect(db: &Connection) -> Value {
    let mut tables = json!({});
    for table in [
        "sessions",
        "messages",
        "state_meta",
        "system_prompts",
        "session_model_usage",
        "gateway_routing",
    ] {
        let count = db
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
                r.get::<_, i64>(0)
            })
            .ok();
        tables[table] = json!({"available":count.is_some(),"rows":count});
    }
    let integrity = db
        .query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0))
        .ok();
    let foreign = db
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
            [],
            |r| r.get::<_, bool>(0),
        )
        .unwrap_or(false);
    let consistent=db.query_row("SELECT NOT EXISTS(SELECT 1 FROM sessions s WHERE s.row_count!=(SELECT count(*) FROM messages WHERE session_id=s.id)) AND NOT EXISTS(SELECT 1 FROM messages WHERE NOT json_valid(body) OR NOT EXISTS(SELECT 1 FROM sessions WHERE id=messages.session_id))",[],|r|r.get::<_,bool>(0)).unwrap_or(false);
    json!({"ok":foreign && consistent && integrity.as_deref()==Some("ok"),"tables":tables,"integrity_check":integrity,"foreign_key_check":foreign,"consistent":consistent})
}

/// Salvage only decoded transcripts. Runtime ownership and delivery state are never inferred.
fn salvage(
    src: &Connection,
    dst: &mut Connection,
    chunk: usize,
    cb: &mut Progress<'_>,
) -> Result<Value, Error> {
    let tx = dst.transaction().map_err(other)?;
    tx.pragma_update(None, "application_id", APP_ID)
        .map_err(other)?;
    tx.execute_batch("PRAGMA user_version=3;
        CREATE TABLE sessions(id TEXT PRIMARY KEY,revision INTEGER NOT NULL,phase TEXT NOT NULL,row_count INTEGER NOT NULL,todos TEXT NOT NULL,updated_at INTEGER,archived INTEGER NOT NULL DEFAULT 0,pinned INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE messages(session_id TEXT NOT NULL REFERENCES sessions(id),seq INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(session_id,seq));
        CREATE TABLE state_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);").map_err(other)?;
    let mut stmt = src
        .prepare("SELECT session_id,body FROM messages ORDER BY session_id,seq")
        .map_err(source_error)?;
    let mut rows = stmt.query([]).map_err(source_error)?;
    let (mut copied, mut skipped, mut interrupted) = (0usize, 0usize, false);
    loop {
        let row = match rows.next() {
            Ok(Some(r)) => r,
            Ok(None) => break,
            Err(_) => {
                interrupted = true;
                break;
            }
        };
        let (Ok(id), Ok(body)) = (row.get::<_, String>(0), row.get::<_, String>(1)) else {
            skipped += 1;
            continue;
        };
        if id.is_empty() || !serde_json::from_str::<Value>(&body).is_ok_and(|v| v.is_object()) {
            skipped += 1;
            continue;
        }
        tx.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,archived) VALUES(?1,0,'recovered',0,'{\"revision\":0,\"todos\":[]}',1) ON CONFLICT(id) DO NOTHING",[&id]).map_err(other)?;
        tx.execute(
            "INSERT INTO messages SELECT id,row_count,?2 FROM sessions WHERE id=?1",
            [&id, &body],
        )
        .map_err(other)?;
        tx.execute(
            "UPDATE sessions SET row_count=row_count+1 WHERE id=?1",
            [&id],
        )
        .map_err(other)?;
        copied += 1;
        if copied % chunk == 0 {
            if let Some(f) = cb.as_mut() {
                f(&facts(
                    json!({"table":"messages","copied_rows":copied,"skipped":skipped}),
                ));
            }
        }
    }
    if copied == 0 {
        return Err(Error::Source("no readable transcript rows".into()));
    }
    tx.commit().map_err(other)?;
    Ok(
        json!({"messages":{"status":"partial","copied_rows":copied,"skipped":skipped,"scan_interrupted":interrupted},"sessions":{"status":"reconstructed"},"metadata":"not recovered"}),
    )
}

pub fn recover_session_database(
    source: &Path,
    output: &Path,
    options: RecoveryOptions<'_>,
    mut progress_cb: Progress<'_>,
) -> Result<Facts, Error> {
    if options.chunk_size == 0 {
        return Err(Error::Safety("positive chunk size required".into()));
    }
    let mut src = open(source, false, 5.0).map_err(source_error)?;
    let snapshot = src.transaction().map_err(source_error)?;
    validate(&snapshot).map_err(source_error)?;
    let inspection = inspect(&snapshot);
    let healthy = inspection["ok"] == true;
    let mut report = facts(
        json!({"source":source,"output":output,"inspection":inspection,"inspect_only":options.inspect_only,"allow_partial":options.allow_partial}),
    );
    if let Some(f) = progress_cb.as_mut() {
        f(&report);
    }
    if options.inspect_only {
        return Ok(report);
    }
    if !healthy && !options.allow_partial {
        return Err(Error::Source(
            "source failed verification; partial salvage requires explicit permission".into(),
        ));
    }
    let home = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let out = home.join(
        output
            .file_name()
            .ok_or_else(|| Error::Safety("invalid destination".into()))?,
    );
    let original = source.canonicalize()?;
    vacant(&original, &out)?;
    let stage = Staged::new(options.work_dir.unwrap_or(&home)).map_err(other)?;
    let mut dst = open(&stage.0, true, 5.0).map_err(other)?;
    let copy = if healthy {
        copy_pages(&snapshot, &mut dst, BACKUP_TIMEOUT_S).map_err(other)?;
        json!({"status":"snapshot","tables":inspection["tables"]})
    } else {
        salvage(&snapshot, &mut dst, options.chunk_size, &mut progress_cb)?
    };
    report.insert("copy".into(), copy);
    dst.execute_batch("PRAGMA journal_mode=DELETE;")
        .map_err(other)?;
    dst.close().map_err(|(_, e)| other(e))?;
    let verified = open(&stage.0, false, 5.0).map_err(other)?;
    validate(&verified).map_err(other)?;
    let verification = inspect(&verified);
    if verification["ok"] != true || (healthy && verification["tables"] != inspection["tables"]) {
        return Err(Error::Other("recovery verification failed".into()));
    }
    drop(verified);
    fs::File::open(&stage.0)?.sync_all()?;
    vacant(&original, &out)?;
    fs::hard_link(&stage.0, &out)?;
    report.insert("verification".into(), verification);
    report.insert("partial".into(), json!(!healthy));
    report.insert("ok".into(), json!(true));
    Ok(report)
}

pub const ORDERED_DEPENDENT_TABLES: &[&str] = &[
    "messages",
    "session_model_usage",
    "compression_locks",
    "telegram_dm_topic_bindings",
];

pub const ORDERED_TOPIC_TABLES: &[&str] = &["telegram_dm_topic_mode", "telegram_dm_topic_bindings"];

pub const ORDERED_RUNTIME_TABLES: &[&str] = &[
    "runtime_epoch",
    "session_admissions",
    "worker_executions",
    "worker_receipts",
];

pub const ORDERED_GENERATED_META_KEYS: &[&str] = &[
    "fts_storage_version",
    "fts_optimize_available",
    "fts_rebuild_high_water",
    "fts_rebuild_progress",
    "fts_cjk_stale",
    "fts_cjk_rebuild_high_water",
    "fts_cjk_rebuild_progress",
    "telegram_dm_topic_schema_version",
    "fts_tool_full_content_high_water",
    "fts_self_repair",
];

pub fn matches_canonical_tables(value: &str) -> bool {
    matches!(
        value,
        "system_prompts"
            | "sessions"
            | "messages"
            | "session_model_usage"
            | "compression_locks"
            | "gateway_routing"
            | "async_delegations"
    )
}

pub const MAX_SALVAGE_RANGE_QUERIES: usize = 10_000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        fts_storage_version,
    }
    TableReport {
        available,
        rows,
        status,
    }
}

crate::native::inputs::required! {
    Bounds {
        high,
        low,
    }
    Info {
        size,
    }
    Inspection {
        source_fingerprint,
        tables,
    }
    Item {
        high,
        low,
    }
    Probe {
        bound,
        capped,
    }
    Refusal {
        detail,
    }
    Report {
        errors,
        tables,
        warnings,
    }
    Result {
        copied_rows,
        edge_probes,
        errors,
        excluded_rows,
        fallback_edges,
        range_queries,
        skipped_rowid_ranges,
    }
    Rows {
        high,
        low,
    }
    Verification {
        errors,
        healthy,
        loss_detected,
        schema_version,
        warnings,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    MessageColumns {
        timestamp ["timestamp"],
    }
    SessionColumns {
        started_at ["started_at"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    TableReport {
        available_or_rows ["available", "rows"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Bounds {
        empty,
        errors || [],
        high,
        low,
    }
    Cleanup {
        messages_removed || 0,
        messages_retained || 0,
        sessions_reconstructed || 0,
    }
    Counts {
        messages,
        sessions,
    }
    Inspection {
        errors,
        recoverable,
    }
    Mapping {
        unrecognized_layout_rows || 0,
        unrecognized_layout_widths || {},
    }
    OrphanCleanup {
        total_removed_or_relinked || 0,
    }
    Refusal {
        detail,
    }
}

crate::native::inputs::edits! {
    Result {
        pop_source_rows remove ["source_rows"],
        setdefault_aggregate_edges insert ["aggregate_edges"] => [],
    }
}

crate::native::inputs::assign! {
    Report {
        set_journal_mode ["journal_mode"],
        set_recoverable ["recoverable"],
        set_tables ["tables"],
    }
    Result {
        set_bound ["bound"],
        set_columns ["columns"],
        set_edge_probes ["edge_probes"] => [],
        set_error ["error"],
        set_excluded_keys ["excluded_keys"],
        set_finalized ["finalized"] => true,
        set_query_limit_reached ["query_limit_reached"],
        set_rowid_bounds ["rowid_bounds"],
        set_rows ["rows"],
        set_session_prompt_refs_cleared ["session_prompt_refs_cleared"],
        set_sessions_parent_cleared ["sessions_parent_cleared"],
        set_skipped_rowid_span ["skipped_rowid_span"],
        set_source_meta_rows ["source_meta_rows"],
        set_status ["status"],
        set_system_prompts_removed ["system_prompts_removed"],
        set_total_removed_or_relinked ["total_removed_or_relinked"],
    }
    Rows {
        set_high ["high"],
        set_low ["low"],
    }
    Verification {
        set_complete ["complete"],
        set_foreign_key_check ["foreign_key_check"],
        set_fts_checks ["fts_checks"],
        set_fts_meta ["fts_meta"],
        set_healthy ["healthy"],
        set_integrity_check ["integrity_check"],
        set_journal_mode ["journal_mode"],
        set_loss_detected ["loss_detected"] => true,
        set_opens_cleanly ["opens_cleanly"],
        set_pending_fts_keys ["pending_fts_keys"],
        set_schema_version ["schema_version"],
        set_table_counts ["table_counts"],
    }
}

crate::native::inputs::checks! {
    Bounds {
        has_empty ["empty"] truthy,
        high_is_null ["high"] eq => null,
        low_is_null ["low"] eq => null,
    }
    Inspection {
        has_recoverable ["recoverable"] truthy,
    }
    Refusal {
        has_detail ["detail"] truthy,
    }
    TableReport {
        has_available ["available"] truthy,
        rows_is_null ["rows"] eq => null,
    }
}
