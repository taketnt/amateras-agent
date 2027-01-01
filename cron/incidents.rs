//! Durable incident signatures share the profile's execution database.
use super::{
    jobs_error_text::sanitize_persisted_error,
    jobs_time::{now_epoch, utc_iso},
};
use rusqlite::{params, Connection, OptionalExtension, Result, TransactionBehavior};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub const INCIDENT_STATES: [&str; 4] = ["detected", "alerted", "resolved", "closed"];
pub const DELIVERY_FAILURE_TYPE: &str = "delivery_failed";
pub const MAX_ERROR_CHARS: usize = 500;

fn normalize(error: &str) -> String {
    error
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn omit_duration(s: &str) -> Option<&str> {
    let mut tail = s.trim_start_matches(|c: char| c.is_ascii_digit());
    if tail.len() == s.len() {
        return None;
    }
    if let Some(decimal) = tail.strip_prefix('.') {
        let rest = decimal.trim_start_matches(|c: char| c.is_ascii_digit());
        if rest.len() != decimal.len() {
            tail = rest;
        }
    }
    tail = tail.trim_start();
    for unit in [
        "ms", "seconds", "second", "secs", "sec", "s", "minutes", "minute", "mins", "min", "m",
        "hours", "hour", "hrs", "hr", "h",
    ] {
        if let Some(after) = tail.strip_prefix(unit) {
            if !after.starts_with(word) {
                return Some(after);
            }
        }
    }
    None
}
pub fn error_signature(job_id: &str, error: &str) -> String {
    let text = normalize(error);
    let mut tail = text.as_str();
    let mut out = String::new();
    let mut boundary = true;
    while let Some(c) = tail.chars().next() {
        if let Some(after) = boundary.then(|| omit_duration(tail)).flatten() {
            out.push_str("#s");
            tail = after;
            boundary = false;
        } else {
            out.push(c);
            boundary = !word(c);
            tail = &tail[c.len_utf8()..];
        }
    }
    let short: String = out.chars().take(200).collect();
    let digest = Sha256::new()
        .chain_update(job_id.as_bytes())
        .chain_update(short.as_bytes())
        .finalize();
    format!("{digest:x}")[..12].to_owned()
}
pub fn classify_failure_type(error: &str) -> &'static str {
    let s = normalize(error);
    let code = |v: &str| s.split(|c| !word(c)).any(|token| token == v);
    let has = |items: &[&str]| items.iter().any(|v| s.contains(*v));
    if code("429") || has(&["rate limit", "usage limit", "quota"]) {
        "rate_limit"
    } else if has(&["timeout", "timed out"]) {
        "timeout"
    } else if code("401") || has(&["unauthorized", "auth"]) {
        "auth"
    } else if s.contains("deliver") {
        "delivery"
    } else if has(&["config", "validation"]) {
        "config"
    } else if has(&["script", "no_agent"]) {
        "script"
    } else if has(&["agent", "model", "provider", "inference"]) {
        "agent"
    } else {
        "unknown"
    }
}

pub struct Incidents(Connection);
impl Incidents {
    pub fn open(home: &Path) -> std::result::Result<Self, String> {
        let dir = home.join("cron");
        let mut mkdir = fs::DirBuilder::new();
        mkdir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            mkdir.mode(0o700);
        }
        mkdir.create(&dir).map_err(|e| e.to_string())?;
        Connection::open(dir.join("executions.db"))
            .and_then(Self::from_connection)
            .map_err(|e| e.to_string())
    }
    pub fn from_connection(mut db: Connection) -> Result<Self> {
        db.pragma_update(None, "synchronous", "FULL")?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS cron_incidents (
            id TEXT PRIMARY KEY,job_id TEXT NOT NULL,error_sig TEXT NOT NULL,state TEXT NOT NULL,
            failure_type TEXT NOT NULL DEFAULT 'unknown',first_seen_at TEXT NOT NULL,last_seen_at TEXT NOT NULL,
            acked_at TEXT,alerted_at TEXT,closed_at TEXT,error TEXT NOT NULL,output_file TEXT);
            CREATE INDEX IF NOT EXISTS idx_cron_incidents_job ON cron_incidents(job_id);
            CREATE INDEX IF NOT EXISTS idx_cron_incidents_state ON cron_incidents(state)")?;
        let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('cron_incidents') WHERE name='alerted_at')",[],|r|r.get(0))?;
        if !exists {
            tx.execute_batch("ALTER TABLE cron_incidents ADD COLUMN alerted_at TEXT")?;
        }
        tx.commit()?;
        Ok(Self(db))
    }
    pub fn upsert_incident(
        &mut self,
        job_id: &str,
        error: &str,
        failure_type: Option<&str>,
        output_file: Option<&str>,
    ) -> Result<(String, bool)> {
        let sig = error_signature(job_id, error);
        let id = format!("{}_{sig}", job_id.chars().take(6).collect::<String>());
        let stored: String = sanitize_persisted_error(error)
            .chars()
            .take(MAX_ERROR_CHARS)
            .collect();
        let kind = failure_type
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| classify_failure_type(error));
        let now = utc_iso(now_epoch());
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old: Option<String> = tx
            .query_row("SELECT state FROM cron_incidents WHERE id=?", [&id], |r| {
                r.get(0)
            })
            .optional()?;
        tx.execute("INSERT INTO cron_incidents(id,job_id,error_sig,state,failure_type,first_seen_at,last_seen_at,error,output_file)
            VALUES(?1,?2,?3,'detected',?4,?5,?5,?6,?7) ON CONFLICT(id) DO UPDATE SET
            last_seen_at=excluded.last_seen_at,error=excluded.error,failure_type=excluded.failure_type,output_file=excluded.output_file,
            state=CASE WHEN state='resolved' THEN 'detected' ELSE state END,
            alerted_at=CASE WHEN state='resolved' THEN NULL ELSE alerted_at END,
            closed_at=CASE WHEN state='resolved' THEN NULL ELSE closed_at END",
            params![id,job_id,sig,kind,now,stored,output_file])?;
        tx.commit()?;
        Ok((id, matches!(old.as_deref(), None | Some("resolved"))))
    }
    pub fn set_incident_state(&self, id: &str, state: &str) -> Result<bool> {
        if !INCIDENT_STATES.contains(&state) {
            return Ok(false);
        }
        let now = utc_iso(now_epoch());
        self.0
            .execute(
                "UPDATE cron_incidents SET state=?1,
            alerted_at=CASE WHEN ?1='alerted' THEN ?2 ELSE alerted_at END,
            acked_at=CASE WHEN ?1='closed' THEN ?2 ELSE acked_at END,
            closed_at=CASE WHEN ?1='closed' THEN ?2 ELSE closed_at END
            WHERE id=?3 AND state<>'closed' AND (state<>?1 OR ?1='alerted')",
                params![state, now, id],
            )
            .map(|n| n > 0)
    }
    pub fn ack_incident(&self, id: &str) -> Result<bool> {
        self.set_incident_state(id, "closed")
    }
    fn resolve_open(&self, job: &str, delivery: bool) -> Result<usize> {
        self.0.execute("UPDATE cron_incidents SET state='resolved',closed_at=? WHERE job_id=? AND state IN ('detected','alerted') AND (failure_type=?)=?",params![utc_iso(now_epoch()),job,DELIVERY_FAILURE_TYPE,delivery])
    }
    pub fn resolve_delivery_incidents(&self, job: &str) -> Result<usize> {
        self.resolve_open(job, true)
    }
    pub fn close_incidents_for_recovered_job(&self, job: &str) -> Result<usize> {
        self.resolve_open(job, false)
    }
    fn row(row: &rusqlite::Row<'_>) -> Result<Value> {
        let mut record = serde_json::Map::new();
        for name in row.as_ref().column_names() {
            record.insert(
                name.to_owned(),
                row.get::<_, Option<String>>(name)?
                    .map_or(Value::Null, Value::String),
            );
        }
        Ok(Value::Object(record))
    }
    pub fn get_incident(&self, id: &str) -> Result<Option<Value>> {
        self.0
            .query_row("SELECT * FROM cron_incidents WHERE id=?", [id], Self::row)
            .optional()
    }
    pub fn list_incidents(&self, state: Option<&str>) -> Result<Vec<Value>> {
        if state.is_some_and(|s| !INCIDENT_STATES.contains(&s)) {
            return Ok(Vec::new());
        }
        let mut stmt=self.0.prepare("SELECT * FROM cron_incidents WHERE ?1 IS NULL OR state=?1 ORDER BY julianday(last_seen_at) DESC,last_seen_at DESC,id DESC")?;
        let rows = stmt.query_map([state], Self::row)?;
        rows.collect()
    }
    pub fn count_incidents(&self, state: Option<&str>) -> Result<usize> {
        if state.is_some_and(|s| !INCIDENT_STATES.contains(&s)) {
            return Ok(0);
        }
        self.0.query_row(
            "SELECT COUNT(*) FROM cron_incidents WHERE ?1 IS NULL OR state=?1",
            [state],
            |r| r.get(0),
        )
    }
}

crate::native::patterns::compiled!(
    DURATION_PATTERN,
    r#"\b\d+(?:\.\d+)?\s*(?:ms|s|secs?|seconds?|m|mins?|minutes?|h|hrs?|hours?)\b"#
);

pub const MAX_SIGNATURE_ERROR_CHARS: usize = 200;

crate::native::inputs::required! {
    Row {
        n,
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn varying_duration_does_not_split_incidents() {
        assert_eq!(
            error_signature("j", "Timed out 1.2 minutes"),
            error_signature("j", "TIMED  OUT 40ms")
        );
        assert_eq!(classify_failure_type("provider timeout 429"), "rate_limit");
        assert_eq!(classify_failure_type("x429y"), "unknown");
    }
    #[test]
    fn only_resolved_incidents_reopen() -> Result<()> {
        let mut store = Incidents::from_connection(Connection::open_in_memory()?)?;
        let (id, new) = store.upsert_incident("j", "timeout 3s", None, None)?;
        assert!(new);
        assert!(store.set_incident_state(&id, "alerted")?);
        assert!(store.set_incident_state(&id, "alerted")?);
        store.upsert_incident("j", "lane", Some(DELIVERY_FAILURE_TYPE), None)?;
        assert_eq!(store.close_incidents_for_recovered_job("j")?, 1);
        assert_eq!(store.resolve_delivery_incidents("j")?, 1);
        assert!(store.upsert_incident("j", "timeout 4s", None, None)?.1);
        assert_eq!(store.get_incident(&id)?.unwrap()["state"], "detected");
        assert!(store.ack_incident(&id)?);
        assert!(!store.upsert_incident("j", "timeout 5s", None, None)?.1);
        assert_eq!(store.count_incidents(None)?, 2);
        assert_eq!(store.list_incidents(Some("closed"))?.len(), 1);
        Ok(())
    }
}
