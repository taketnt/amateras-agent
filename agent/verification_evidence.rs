//! Passive local evidence recording for explicitly completed verification runs.
use super::coding_context::workspace_root;
use crate::{
    amateras_constants::get_amateras_home, hermes_cli::sqlite_util, sqlite_support::Options,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::{env, fs, path::Path};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
CREATE TABLE IF NOT EXISTS verification_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            created_at TEXT NOT NULL,
            session_id TEXT NOT NULL,
            cwd TEXT NOT NULL,
            root TEXT NOT NULL,
            command TEXT NOT NULL,
            canonical_command TEXT NOT NULL,
            kind TEXT NOT NULL,
            scope TEXT NOT NULL,
            status TEXT NOT NULL,
            exit_code INTEGER NOT NULL,
            output_summary TEXT NOT NULL
        );
CREATE TABLE IF NOT EXISTS verification_state (
            session_id TEXT NOT NULL,
            root TEXT NOT NULL,
            last_event_id INTEGER,
            last_edit_at TEXT,
            changed_paths_json TEXT NOT NULL DEFAULT '[]',
            PRIMARY KEY (session_id, root)
        );
CREATE INDEX IF NOT EXISTS idx_verification_events_session_root
        ON verification_events(session_id, root, id DESC);
INSERT OR IGNORE INTO meta(key,value) VALUES ('schema_version','1');";

fn configured(raw: &str) -> bool {
    let enabled = |v: &str| {
        matches!(
            v.trim()
                .trim_matches(['"', '\''])
                .to_ascii_lowercase()
                .as_str(),
            "true" | "on" | "yes" | "1" | "auto"
        )
    };
    let raw = raw.trim_start_matches('\u{feff}');
    if let Ok(cfg) = serde_json::from_str::<Value>(raw) {
        let flag = &cfg["agent"]["verify_on_stop"];
        return flag
            .as_bool()
            .unwrap_or_else(|| flag.as_str().is_some_and(enabled));
    }
    let mut inside = false;
    let mut seen = false;
    let mut found = None;
    let mut indent = 0;
    for line in raw.lines() {
        let line = line.split('#').next().unwrap_or("").trim_end();
        if line.is_empty() {
            continue;
        }
        let depth = line.len() - line.trim_start().len();
        if depth == 0 {
            inside = line.strip_prefix("agent:").is_some_and(str::is_empty);
            if inside && seen {
                return false;
            }
            seen |= inside;
        } else if inside {
            if indent == 0 {
                indent = depth;
            }
            if depth == indent {
                if let Some(flag) = line.trim_start().strip_prefix("verify_on_stop:") {
                    if found.is_some() {
                        return false;
                    }
                    found = Some(enabled(flag));
                }
            }
        }
    }
    found.unwrap_or(false)
}

fn ledger_enabled(home: &Path) -> bool {
    if let Some(raw) = env::var_os("AMATERAS_VERIFY_ON_STOP") {
        return !matches!(
            raw.to_string_lossy().trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        );
    }
    let path = home.join("config.yaml");
    path.is_file()
        && !path.is_symlink()
        && fs::read_to_string(path).is_ok_and(|raw| configured(&raw))
}

pub fn summarize_output(output: &str) -> String {
    let text = output.trim();
    let count = text.chars().count();
    if count <= 2000 {
        return text.into();
    }
    let head = text.chars().take(666).collect::<String>();
    let tail = text.chars().skip(count - 1334).collect::<String>();
    format!("{head}\n... [{} chars omitted] ...\n{tail}", count - 2000)
}

fn prune(db: &Connection, sid: &str, root: &str) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM verification_events WHERE session_id=?1 AND root=?2
         AND id NOT IN (SELECT id FROM verification_events WHERE session_id=?1 AND root=?2
                        ORDER BY id DESC LIMIT 100)
         AND id NOT IN (SELECT last_event_id FROM verification_state WHERE last_event_id IS NOT NULL)",
        [sid, root],
    )?;
    db.execute_batch(
        "DELETE FROM verification_state WHERE last_edit_at < strftime('%Y-%m-%dT%H:%M:%f+00:00','now','-30 days')
         OR (last_edit_at IS NULL AND last_event_id IN (
             SELECT id FROM verification_events WHERE created_at < strftime('%Y-%m-%dT%H:%M:%f+00:00','now','-30 days')));
         DELETE FROM verification_events WHERE created_at < strftime('%Y-%m-%dT%H:%M:%f+00:00','now','-30 days')
         AND id NOT IN (SELECT last_event_id FROM verification_state WHERE last_event_id IS NOT NULL);
         DELETE FROM verification_events WHERE id NOT IN (SELECT id FROM verification_events ORDER BY id DESC LIMIT 10000)
         AND id NOT IN (SELECT last_event_id FROM verification_state WHERE last_event_id IS NOT NULL);"
    )
}

fn record(
    db: &Connection,
    cwd: &str,
    root: &str,
    sid: &str,
    ok: bool,
    scope: &str,
    output: &str,
) -> rusqlite::Result<()> {
    let status = if ok { "passed" } else { "failed" };
    db.execute(
        "INSERT INTO verification_events(created_at,session_id,cwd,root,command,canonical_command,
            kind,scope,status,exit_code,output_summary)
         VALUES(strftime('%Y-%m-%dT%H:%M:%f+00:00','now'),?1,?2,?3,'amateras verify',
            'amateras verify','verify',?4,?5,?6,?7)",
        params![
            sid,
            cwd,
            root,
            scope,
            status,
            if ok { 0 } else { 1 },
            summarize_output(output)
        ],
    )?;
    let id = db.last_insert_rowid();
    db.execute(
        "INSERT INTO verification_state(session_id,root,last_event_id,last_edit_at,changed_paths_json)
         VALUES(?1,?2,?3,NULL,'[]') ON CONFLICT(session_id,root) DO UPDATE
         SET last_event_id=excluded.last_event_id,last_edit_at=NULL,changed_paths_json='[]'",
        params![sid, root, id],
    )?;
    if ok && scope == "full" {
        db.execute(
            "UPDATE verification_state SET last_event_id=?1,last_edit_at=NULL,changed_paths_json='[]'
             WHERE root=?2 AND session_id != ?3",
            params![id, root, sid],
        )?;
    }
    prune(db, sid, root)
}

/// Call only for a local CLI run. Hosted agent output must never be routed here.
pub fn record_verify_run(
    root: &Path,
    session_id: Option<&str>,
    ok: bool,
    scope: &str,
    output: &str,
) -> Result<(), String> {
    let home = get_amateras_home()?;
    if !ledger_enabled(&home) {
        return Ok(());
    }
    if !matches!(scope, "full" | "targeted") {
        return Err("unknown verification scope".into());
    }
    let cwd = root.canonicalize().map_err(|e| e.to_string())?;
    let workspace = workspace_root(&cwd).unwrap_or_else(|| cwd.clone());
    let path = home.join("verification_evidence.db");
    if path.is_symlink() || (path.exists() && !path.is_file()) {
        return Err("unsafe verification database path".into());
    }
    fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if !path.exists() {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && !path.is_symlink() => {}
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    let options = Options {
        busy_timeout_ms: 5000,
        apply_wal_with_fallback: None,
        wal_lock_retries: 1,
        foreign_keys: false,
        synchronous_full: true,
    };
    let db = sqlite_util::open_db(&path, &options, |_| Ok(())).map_err(|e| e.to_string())?;
    sqlite_util::transaction(db, true, |db| {
        db.execute_batch(SCHEMA)?;
        let version = db
            .query_row(
                "SELECT value FROM meta WHERE key='schema_version'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        if version.as_deref() != Some("1") {
            return Err(rusqlite::Error::InvalidQuery);
        }
        record(
            db,
            &cwd.to_string_lossy(),
            &workspace.to_string_lossy(),
            session_id.filter(|s| !s.is_empty()).unwrap_or("default"),
            ok,
            scope,
            output,
        )
    })
    .map_err(|e| e.to_string())
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ShellSegment {
        tokens: Vec<String>,
        following_operator: Option<String> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct VerificationEvidence {
        command: String,
        canonical_command: String,
        kind: String,
        scope: String,
        status: String,
        exit_code: i64,
        cwd: String,
        root: String,
        session_id: String,
        output_summary: String => "",
    }
}

crate::native::patterns::compiled!(WINDOWS_EXE_SUFFIX_PATTERN, r#"(?i)\.(?:exe|bat|cmd)$"#);

crate::native::patterns::compiled!(TIMEOUT_DURATION_PATTERN, r#"^\d+(?:\.\d+)?[smhd]?$"#);

crate::native::patterns::compiled!(
    INTERPRETER_FLAG_PATTERN,
    r#"\A(?:^-(?:[IBuEsSOd]+|3(?:\.\d+)?|[WX].*)$)"#
);

pub const MAX_OUTPUT_SUMMARY_CHARS: usize = 2000;
pub const MAX_EVIDENCE_AGE_DAYS: usize = 30;
pub const MAX_EVENTS_PER_SESSION_ROOT: usize = 100;
pub const MAX_TOTAL_UNREFERENCED_EVENTS: usize = 10_000;
pub const MAX_UNATTRIBUTED_RUNS: usize = 256;

crate::native::inputs::required! {
    Event {
        created_at,
    }
    Evidence {
        status,
    }
    Row {
        changed_paths_json,
    }
    State {
        last_edit_at,
        last_event_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Lowered {
        check ["check"],
        test ["test"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Facts {
        root,
        verify_commands ["verifyCommands"] || [],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_and_unicode_summary() {
        assert!(!configured("agent:\n  other:\n    verify_on_stop: true"));
        assert!(configured("agent:\n  verify_on_stop: true # explicit"));
        assert!(!configured("{}"));
        let value = summarize_output(&"字".repeat(2001));
        assert!(value.contains("1 chars omitted"));
        assert_eq!(value.matches('字').count(), 2000);
    }

    #[test]
    fn only_full_pass_clears_other_edits() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(SCHEMA)?;
        db.execute(
            "INSERT INTO verification_state(session_id,root,last_edit_at)
            VALUES('other','/repo','2999-01-01')",
            [],
        )?;
        let edited =
            || {
                db.query_row(
            "SELECT last_edit_at IS NOT NULL FROM verification_state WHERE session_id='other'",
            [], |row| row.get::<_, bool>(0))
            };
        record(&db, "/repo", "/repo", "one", true, "targeted", "")?;
        assert!(edited()?);
        record(&db, "/repo", "/repo", "one", false, "full", "")?;
        assert!(edited()?);
        record(&db, "/repo", "/repo", "one", true, "full", "")?;
        assert!(!edited()?);
        Ok(())
    }
}
