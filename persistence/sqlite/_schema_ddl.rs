use rusqlite::{Connection, Result, TransactionBehavior};

/// Add compression state to an existing Amateras session store on first use.
/// Do not change the database version or reset existing cooldowns.
pub fn ensure_compression_schema(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let cols = tx
        .prepare("SELECT name FROM pragma_table_info('sessions')")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>>>()?;
    for (name, ty) in [
        ("source", "TEXT NOT NULL DEFAULT 'local'"),
        ("model_config", "TEXT"),
        ("parent_session_id", "TEXT"),
        ("created_source", "TEXT"),
        ("system_prompt", "TEXT"),
        ("ended_at", "REAL"),
        ("started_at", "REAL"),
        ("last_activity_at", "REAL"),
        ("end_reason", "TEXT"),
        ("compression_failure_cooldown_until", "REAL"),
        ("compression_failure_error", "TEXT"),
        ("compression_fallback_streak", "INTEGER NOT NULL DEFAULT 0"),
        (
            "compression_ineffective_count",
            "INTEGER NOT NULL DEFAULT 0",
        ),
        ("compression_recovery_deadline", "REAL"),
        ("compression_overload_streak", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !cols.iter().any(|col| col == name) {
            tx.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {name} {ty};"))?;
        }
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS compression_locks(
 session_id TEXT PRIMARY KEY,holder TEXT NOT NULL,acquired_at REAL NOT NULL,expires_at REAL NOT NULL);
 CREATE INDEX IF NOT EXISTS idx_compression_locks_expires ON compression_locks(expires_at);
 CREATE TABLE IF NOT EXISTS gateway_hygiene_state(
 session_key TEXT PRIMARY KEY,failure_streak INTEGER NOT NULL DEFAULT 0);
 CREATE TABLE IF NOT EXISTS session_turn_leases(
 conversation_id TEXT PRIMARY KEY,holder TEXT NOT NULL,acquired_at REAL NOT NULL,expires_at REAL NOT NULL);")?;
    tx.commit()
}

pub const ORDERED_FTS5_SHADOW_SUFFIXES: &[&str] = &["content", "data", "docsize", "idx", "config"];

pub const ORDERED_FTS_TRIGRAM_EXCLUDED_SOURCES: &[&str] = &["cron", "subagent"];

pub const FTS_TOOL_CONTENT_PREFIX_CHARS: usize = 8_192;

crate::native::inputs::selectors! {
    @module membership;
    Stored {
        messages_fts ["messages_fts"],
        messages_fts_src ["messages_fts_src"],
        tool_name ["tool_name"],
    }
}
