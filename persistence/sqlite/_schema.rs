//! Schema probes, generation stamps and post-commit index maintenance.
//! Base table creation and version upgrades belong to conversation::sessions.
use super::{
    _state::{
        common::{escape_like, fts_rebuild_admission},
        errors::STATE_DB_GENERATION_KEY,
    },
    authority::{admissions, bindings, runtime},
    conversation::{
        _store::{reply_hold_rows, search, usage},
        lineage,
        sessions::APP_ID,
    },
    housekeeping::state_meta,
};
use rusqlite::{Connection, Error, Result, Transaction, TransactionBehavior};
use std::{path::Path, time::Duration};
pub const CURRENT_VERSION: i64 = 3;

pub fn schema_read_probe_statements() -> &'static [&'static str] {
    &[
        "SELECT id,revision,phase,row_count,todos,updated_at,archived,pinned FROM sessions LIMIT 0",
        "SELECT session_id,seq,body FROM messages LIMIT 0",
        "SELECT key,value FROM state_meta LIMIT 0",
    ]
}
pub fn declared_schema_drift(db: &Connection) -> Result<Option<String>> {
    let app: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if app != APP_ID || version != CURRENT_VERSION {
        return Ok(Some(format!(
            "Unsupported database application {app} or version {version}"
        )));
    }
    for sql in schema_read_probe_statements() {
        if let Err(e) = db.prepare(sql) {
            let reason = e.to_string();
            if reason.contains("no such table") || reason.contains("no such column") {
                return Ok(Some(reason));
            }
            return Err(e);
        }
    }
    Ok(None)
}
pub fn apply_declared_schema(tx: &Transaction<'_>) -> Result<()> {
    if declared_schema_drift(tx)?.is_some() {
        return Err(Error::InvalidQuery);
    }
    admissions::ensure_admission_schema(tx)?;
    bindings::ensure_binding_schema(tx)?;
    runtime::ensure_runtime_schema(tx)?;
    super::gateway::routing::ensure_routing_schema(tx)?;
    super::gateway::_delivery_ledger::ensure_obligations_table(tx)?;
    lineage::ensure_lineage_schema(tx)?;
    usage::ensure_usage_schema(tx)?;
    search::ensure_search_schema(tx)?;
    reply_hold_rows::backfill_reply_holds(tx, 256)?;
    Ok(())
}
pub fn generation(db: &Connection) -> Result<Option<String>> {
    state_meta::get(db, STATE_DB_GENERATION_KEY)
}
pub fn ensure_db_file_generation(db: &Connection) -> Result<String> {
    db.execute(
        "INSERT OR IGNORE INTO state_meta(key,value) VALUES(?,lower(hex(randomblob(16))))",
        [STATE_DB_GENERATION_KEY],
    )?;
    generation(db)?
        .filter(|v| !v.is_empty())
        .ok_or(Error::InvalidQuery)
}
pub fn reconcile_state_schema(db: &mut Connection) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    apply_declared_schema(&tx)?;
    ensure_db_file_generation(&tx)?;
    tx.commit()
}
pub fn title_rank(source: Option<&str>) -> usize {
    match source {
        None | Some("user") => 2,
        Some("llm") => 1,
        _ => 0,
    }
}
fn numbered_title(name: &str) -> Option<(&str, u64)> {
    let (base, n) = name.rsplit_once(" #")?;
    if base.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((base, n.parse().ok()?))
}
pub fn next_title_in_lineage(db: &Connection, title: &str) -> Result<String> {
    let base = numbered_title(title).map_or(title, |(b, _)| b);
    let pattern = format!("{} #%", escape_like(base));
    let mut stmt =
        db.prepare("SELECT title FROM sessions WHERE title=? OR title LIKE ? ESCAPE '\\'")?;
    let mut rows = stmt.query([base, &pattern])?;
    let mut n = 0;
    while let Some(r) = rows.next()? {
        let name: String = r.get(0)?;
        n = n.max(numbered_title(&name).map_or(1, |(_, v)| v.max(1)));
    }
    if n == 0 {
        return Ok(base.to_owned());
    }
    Ok(format!(
        "{base} #{}",
        n.checked_add(1).ok_or(Error::InvalidQuery)?
    ))
}
pub fn sqlite_table_exists(db: &Connection, name: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [name],
        |r| r.get(0),
    )
}
pub fn retired_cjk_index_present(db: &Connection) -> Result<bool> {
    sqlite_table_exists(db, "messages_fts_cjk")
}
pub fn fts_layout_drift(db: &Connection) -> Result<bool> {
    let count:i64=db.query_row("SELECT count(*) FROM sqlite_master WHERE type='trigger' AND name IN ('conversation_search_insert','conversation_search_update','conversation_search_delete')",[],|r|r.get(0))?;
    Ok(count != 3
        || !sqlite_table_exists(db, "conversation_search_state")?
        || retired_cjk_index_present(db)?)
}
pub fn retry_deferred_fts_recovery(db: &Connection, path: &Path) -> Result<bool> {
    if search::fts_rebuild_status(db)?.is_none() {
        return Ok(false);
    }
    let Some(_guard) = fts_rebuild_admission(Some(path), Some(Duration::ZERO)) else {
        return Ok(false);
    };
    search::retry_deferred_search_recovery(db)
}
pub fn merge_fts_incrementally(db: &Connection, max_pages: u32, max_commands: u32) -> Result<u32> {
    if max_pages == 0 || max_commands == 0 {
        return Err(Error::InvalidQuery);
    }
    if !sqlite_table_exists(db, "conversation_search_fts")? {
        return Ok(0);
    }
    db.execute(
        "INSERT INTO conversation_search_fts(conversation_search_fts,rank) VALUES('usermerge',2)",
        [],
    )?;
    let mut count = 0;
    for _ in 0..max_commands {
        let before: i64 = db.query_row("SELECT total_changes()", [], |r| r.get(0))?;
        db.execute(
            "INSERT INTO conversation_search_fts(conversation_search_fts,rank) VALUES('merge',?)",
            [max_pages],
        )?;
        count += 1;
        let after: i64 = db.query_row("SELECT total_changes()", [], |r| r.get(0))?;
        if after - before < 2 {
            break;
        }
    }
    Ok(count)
}

pub const ORDERED_RETIRED_CJK_TRIGGERS: &[&str] = &[
    "messages_fts_cjk_insert",
    "messages_fts_cjk_delete",
    "messages_fts_cjk_update",
];

pub const ORDERED_FTS_TABLES: &[&str] = &["messages_fts", "messages_fts_trigram"];

crate::native::patterns::compiled!(NUMBERED_TITLE_PATTERN, r#"^(.*?) #(\d+)$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        chat_type,
        display_name,
        expiry_finalized,
        memory_flushed,
        origin,
        session_id,
    }
    Record {
        attempts => 0,
        holder_pids,
        holders_attempts => 0,
    }
}

pub const FTS_HOLDER_ESCALATE_ATTEMPTS: usize = 3;
pub const FTS_HOLDER_ESCALATE_SECONDS: f64 = 60.0;
pub const FTS_HOLDER_FUTILE_ATTEMPTS: usize = 10;
pub const FTS_HOLDER_FUTILE_SECONDS: f64 = 1800.0;
pub const FTS_STALE_RETRY_SECONDS: f64 = 60.0;
pub const FTS_STALE_RETRY_MAX_SECONDS: f64 = 3600.0;
pub const MESSAGE_UID_BACKFILL_BUDGET_S: f64 = 1.0;

crate::native::inputs::selectors! {
    @module membership;
    Err {
        fts5 ["fts5"],
    }
    OrphanRepaired {
        messages_fts ["messages_fts"],
        messages_fts_trigram ["messages_fts_trigram"],
    }
    PkCols {
        task ["task"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        expiry_finalized_or_memory_flushed ["expiry_finalized", "memory_flushed"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Blob {
        schema_hash,
        tables,
    }
    Entry {
        session_key,
    }
    OriginDict {
        chat_id,
        thread_id,
    }
}
