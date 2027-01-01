//! Job-scoped durable notes. Enforce the UTF-8 budget in the same write
//! transaction as the upsert so simultaneous writers cannot overspend it.
use super::jobs_time::{now_epoch, utc_iso};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const MAX_VALUE_BYTES: usize = 16 * 1024;
pub const MAX_KEY_CHARS: usize = 128;
pub const MAX_JOB_TOTAL_BYTES: usize = 64 * 1024;

pub struct Notepad {
    path: PathBuf,
}

impl Notepad {
    pub fn new(home: &Path) -> Self {
        Self {
            path: home.join("cron/notepad.db"),
        }
    }
    fn connect(&self) -> Result<Connection, String> {
        let mut mkdir = fs::DirBuilder::new();
        mkdir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            mkdir.mode(0o700);
        }
        mkdir
            .create(self.path.parent().unwrap())
            .map_err(|e| e.to_string())?;
        let db = Connection::open(&self.path).map_err(|e| e.to_string())?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS cron_notepad (
            job_id TEXT NOT NULL,key TEXT NOT NULL,value TEXT NOT NULL,updated_at TEXT NOT NULL,
            PRIMARY KEY(job_id,key))",
        )
        .map_err(|e| e.to_string())?;
        Ok(db)
    }
    pub fn set_note(&self, job_id: &str, key: &str, value: &str) -> Result<Value, String> {
        if job_id.is_empty() {
            return Err("job_id must be non-empty".into());
        }
        if key.is_empty() {
            return Err("key must be non-empty".into());
        }
        if key.chars().count() > MAX_KEY_CHARS {
            return Err(format!("key too long (max {MAX_KEY_CHARS} characters)"));
        }
        if value.len() > MAX_VALUE_BYTES {
            return Err(format!(
                "value too large (max {MAX_VALUE_BYTES} bytes per key)"
            ));
        }
        let mut db = self.connect()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let other: usize = tx
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(CAST(key AS BLOB))+LENGTH(CAST(value AS BLOB))),0)
            FROM cron_notepad WHERE job_id=? AND key<>?",
                [job_id, key],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if other + key.len() + value.len() > MAX_JOB_TOTAL_BYTES {
            return Err(format!(
                "notepad full: job '{job_id}' would exceed {MAX_JOB_TOTAL_BYTES} bytes total"
            ));
        }
        let now = utc_iso(now_epoch());
        tx.execute("INSERT INTO cron_notepad(job_id,key,value,updated_at) VALUES(?,?,?,?)
            ON CONFLICT(job_id,key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
            params![job_id,key,value,now]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(json!({"job_id":job_id,"key":key,"value":value,"updated_at":now}))
    }
    pub fn get_note(&self, job_id: &str, key: &str) -> Result<Option<String>, String> {
        self.connect()?
            .query_row(
                "SELECT value FROM cron_notepad WHERE job_id=? AND key=?",
                [job_id, key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())
    }
    pub fn delete_note(&self, job_id: &str, key: &str) -> Result<bool, String> {
        self.connect()?
            .execute(
                "DELETE FROM cron_notepad WHERE job_id=? AND key=?",
                [job_id, key],
            )
            .map(|n| n > 0)
            .map_err(|e| e.to_string())
    }
    pub fn list_notes(&self, job_id: &str) -> Result<Vec<Value>, String> {
        let db = self.connect()?;
        let mut stmt = db
            .prepare("SELECT key,value,updated_at FROM cron_notepad WHERE job_id=? ORDER BY key")
            .map_err(|e| e.to_string())?;
        let rows=stmt.query_map([job_id],|r|Ok(json!({"job_id":job_id,"key":r.get::<_,String>(0)?,"value":r.get::<_,String>(1)?,"updated_at":r.get::<_,String>(2)?}))).map_err(|e|e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }
    pub fn clear_notepad(&self, job_id: &str) -> Result<usize, String> {
        if !self.path.try_exists().map_err(|e| e.to_string())? {
            return Ok(0);
        }
        self.connect()?
            .execute("DELETE FROM cron_notepad WHERE job_id=?", [job_id])
            .map_err(|e| e.to_string())
    }
    pub fn render_notepad_section(&self, job_id: &str) -> String {
        let notes = self.list_notes(job_id).unwrap_or_default();
        if notes.is_empty() {
            return String::new();
        }
        let mut text=format!("## Job notepad (persistent across runs)\nThis scratchpad survives scheduled runs. Use `amateras cron notepad {job_id} set <key> <value>` to update it or `amateras cron notepad {job_id} delete <key>` to remove an entry.\n\n");
        for note in notes {
            text.push_str(&format!(
                "- {}: {}\n",
                note["key"].as_str().unwrap(),
                note["value"].as_str().unwrap()
            ));
        }
        text.push('\n');
        text
    }
}

crate::native::inputs::required! {
    Note {
        key,
        value,
    }
    Row {
        value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, RandomState};
    #[test]
    fn durable_scoped_notes_and_utf8_limits() {
        let home =
            std::env::temp_dir().join(format!("aa-pad-{:x}", RandomState::new().hash_one(1)));
        let pad = Notepad::new(&home);
        assert_eq!(pad.clear_notepad("a").unwrap(), 0);
        assert!(!home.exists());
        assert!(pad.set_note("a", "k", &"日".repeat(6000)).is_err());
        for k in ["c", "b", "a"] {
            pad.set_note("a", k, &"x".repeat(MAX_VALUE_BYTES)).unwrap();
        }
        assert!(pad
            .set_note("a", "d", &"x".repeat(MAX_VALUE_BYTES))
            .is_err());
        pad.set_note("a", "a", "updated").unwrap();
        assert_eq!(
            Notepad::new(&home).get_note("a", "a").unwrap().as_deref(),
            Some("updated")
        );
        assert_eq!(pad.list_notes("a").unwrap()[0]["key"], "a");
        assert_eq!(pad.render_notepad_section("b"), "");
        assert!(pad.delete_note("a", "a").unwrap());
        assert_eq!(pad.clear_notepad("a").unwrap(), 2);
        fs::remove_dir_all(home).unwrap();
    }
}
