//! Shared statements for the Amateras SQLite conversation schema.
use rusqlite::{Connection, OptionalExtension, Result};
use std::collections::HashSet;

pub const MAX_FTS5_QUERY_CHARS: usize = 2048;
pub const SQL_IN_CHUNK: usize = 900;
pub const RECOVERABLE_END_REASONS: &[&str] = &[
    "agent_close",
    "ws_orphan_reap",
    "superseded_by_resume",
    "startup_orphan_reap",
];

/// Run inside the session database's migration transaction. Messages stay in body JSON.
pub fn ensure_store_schema(db: &Connection) -> Result<()> {
    let existing = columns(db, "sessions")?;
    for (name, kind) in [
        ("hidden", "INTEGER NOT NULL DEFAULT 0"),
        ("last_read_at", "REAL"),
        ("workspace_key", "TEXT"),
        ("git_branch", "TEXT"),
        ("git_commit", "TEXT"),
        ("rewind_count", "INTEGER NOT NULL DEFAULT 0"),
        ("model_config", "TEXT"),
        ("system_prompt", "TEXT"),
        ("system_prompt_hash", "TEXT"),
        ("tool_names", "TEXT"),
        ("parent_session_id", "TEXT"),
        ("end_reason", "TEXT"),
        ("started_at", "REAL"),
        ("source", "TEXT"),
        ("ended_at", "REAL"),
        ("title", "TEXT"),
        ("user_id", "TEXT"),
        ("model", "TEXT"),
        ("session_key", "TEXT"),
        ("last_active", "REAL"),
        ("created_source", "TEXT"),
        ("chat_id", "TEXT"),
        ("chat_type", "TEXT"),
        ("thread_id", "TEXT"),
        ("cwd", "TEXT"),
        ("profile_name", "TEXT"),
        ("git_repo_root", "TEXT"),
        ("origin_json", "TEXT"),
        ("display_name", "TEXT"),
        ("title_source", "TEXT"),
        ("last_activity_at", "REAL"),
        ("last_activity_description", "TEXT"),
        ("last_activity_provenance", "TEXT"),
        ("turn_started_at", "REAL"),
        ("runtime_revision", "INTEGER NOT NULL DEFAULT 0"),
        ("runtime_generation", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !existing.contains(name) {
            db.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {name} {kind}"))?;
        }
    }
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS conversation_generations(
            source TEXT NOT NULL,session_key TEXT NOT NULL,generation INTEGER NOT NULL,
            PRIMARY KEY(source,session_key));
        CREATE TABLE IF NOT EXISTS system_prompts(hash TEXT PRIMARY KEY,prompt TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS compression_locks(session_id TEXT PRIMARY KEY,holder TEXT NOT NULL,
            acquired_at REAL NOT NULL,expires_at REAL NOT NULL);
        CREATE TABLE IF NOT EXISTS session_turn_leases(conversation_id TEXT PRIMARY KEY,holder TEXT NOT NULL,
            acquired_at REAL NOT NULL,expires_at REAL NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_session_turn_leases_expires ON session_turn_leases(expires_at);
        CREATE INDEX IF NOT EXISTS idx_sessions_parent_session ON sessions(parent_session_id);
        CREATE INDEX IF NOT EXISTS idx_sessions_prompt_hash ON sessions(system_prompt_hash);
        CREATE INDEX IF NOT EXISTS idx_sessions_tool_names ON sessions(tool_names);")
}

/// Keep the peer's generation after its transcript is pruned.
pub fn conversation_generation(db: &Connection, source: &str, route: &str) -> Result<i64> {
    Ok(db
        .query_row(
            "SELECT generation FROM conversation_generations WHERE source=? AND session_key=?",
            [source.trim(), route.trim()],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default())
}

fn columns(db: &Connection, table: &str) -> Result<HashSet<String>> {
    let mut stmt = db.prepare("SELECT name FROM pragma_table_info(?1)")?;
    let rows = stmt.query_map([table], |row| row.get(0))?;
    rows.collect()
}
pub fn absent_optional_columns(
    db: &Connection,
    table: &str,
    optional: &[&str],
) -> Result<HashSet<String>> {
    let live = columns(db, table)?;
    Ok(optional
        .iter()
        .copied()
        .filter(|s| !live.contains(*s))
        .map(str::to_owned)
        .collect())
}

pub fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}
pub fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}
pub fn id_chunks<T>(ids: &[T]) -> std::slice::Chunks<'_, T> {
    ids.chunks(SQL_IN_CHUNK)
}
pub fn in_one_read<T>(conn: &Connection, read: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    if !conn.is_autocommit() {
        return read(conn);
    }
    let tx = conn.unchecked_transaction()?;
    let value = read(&tx)?;
    tx.rollback()?;
    Ok(value)
}
pub fn launch_stub_filter_sql(db: &Connection) -> Result<&'static str> {
    let admissions:bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='session_admissions')",[],|r|r.get(0))?;
    Ok(if admissions {
        "(s.row_count>0 OR EXISTS(SELECT 1 FROM session_admissions a WHERE a.target_session_id=s.id))"
    } else {
        "s.row_count>0"
    })
}
pub fn source_match_clause(sources: &[String], surfaces: &[String]) -> (String, Vec<String>) {
    if sources.is_empty() {
        return (String::new(), Vec::new());
    }
    if surfaces.is_empty() {
        return (
            format!("s.source IN ({})", placeholders(sources.len())),
            sources.to_vec(),
        );
    }
    let mut labels: Vec<String> = sources
        .iter()
        .filter(|s| s.as_str() != "local")
        .cloned()
        .collect();
    let local = format!(
        "(s.source='local' AND s.created_source IN ({}))",
        placeholders(surfaces.len())
    );
    if labels.is_empty() {
        return (local, surfaces.to_vec());
    }
    let sql = format!("(s.source IN ({}) OR {local})", placeholders(labels.len()));
    labels.extend_from_slice(surfaces);
    (sql, labels)
}
pub struct SenderScope<'a> {
    pub source: &'a str,
    pub user_id: &'a str,
    pub chat_id: &'a str,
    pub include_dms: bool,
}
fn quoted(alias: &str) -> String {
    format!("\"{}\"", alias.replace('"', "\"\""))
}
pub fn sender_scope_sql(scope: Option<&SenderScope<'_>>, alias: &str) -> (String, Vec<String>) {
    let Some(s) = scope else {
        return ("1".into(), vec![]);
    };
    if s.user_id.is_empty() {
        return ("0".into(), vec![]);
    }
    let a = quoted(alias);
    let dm = if s.include_dms {
        format!(" OR {a}.chat_type='dm'")
    } else {
        String::new()
    };
    (
        format!("({a}.source=? AND {a}.user_id=? AND ({a}.chat_id=?{dm}))"),
        vec![s.source.into(), s.user_id.into(), s.chat_id.into()],
    )
}
pub const CONTINUATION_EDGE: &str = "
    p.end_reason='compression' AND COALESCE(c.source,'')!='tool'
    AND NOT (COALESCE(c.created_source,'')='subagent' AND COALESCE(p.created_source,'')!='subagent' AND COALESCE(p.source,'')!='subagent')
    AND CASE WHEN json_valid(c.model_config) THEN
        json_extract(c.model_config,'$._branched_from') IS NULL
        AND json_extract(c.model_config,'$._delegate_from') IS NULL
        AND json_extract(c.model_config,'$._reset_from') IS NULL
        AND json_extract(c.model_config,'$._forked_from') IS NULL
        ELSE c.model_config IS NULL OR c.model_config='' END";

pub fn resume_lineage_ids(db: &Connection, sid: &str) -> Result<Vec<String>> {
    let mut ids = vec![sid.to_owned()];
    let mut stmt = db.prepare(&format!(
        "SELECT p.id FROM sessions c JOIN sessions p ON p.id=c.parent_session_id
        WHERE c.id=? AND {CONTINUATION_EDGE}"
    ))?;
    while ids.len() < 100 {
        let parent: Option<String> = stmt
            .query_row([&ids[ids.len() - 1]], |r| r.get(0))
            .optional()?;
        let Some(parent) = parent else {
            break;
        };
        if ids.contains(&parent) {
            break;
        }
        ids.push(parent);
    }
    ids.reverse();
    Ok(ids)
}
pub fn not_pinned_sql(alias: &str) -> String {
    let a = quoted(alias);
    format!("COALESCE({a}.pinned,0)=0 AND {a}.id NOT IN (
        WITH RECURSIVE tail(id) AS (SELECT id FROM sessions WHERE pinned=1 UNION
        SELECT c.id FROM tail t JOIN sessions p ON p.id=t.id JOIN sessions c ON c.parent_session_id=p.id
        WHERE {CONTINUATION_EDGE}) SELECT id FROM tail)")
}
pub fn sql_session_last_active(alias: &str) -> String {
    let a = quoted(alias);
    format!("COALESCE((SELECT MAX(v) FROM (SELECT {a}.last_activity_at v UNION ALL SELECT {a}.last_active
        UNION ALL SELECT {a}.updated_at UNION ALL SELECT MAX(json_extract(m.body,'$.timestamp'))
        FROM messages m WHERE m.session_id={a}.id AND json_valid(m.body))
        WHERE typeof(v) IN ('integer','real') AND v BETWEEN 0 AND 4200000000),{a}.started_at)")
}

pub const PREVIEW_SCAFFOLD_WINDOW: usize = 400;
