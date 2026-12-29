use super::messages::{append_batch, read_resume};
use crate::{todo::TodoStore, Agent};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

pub(crate) const APP_ID: i64 = 0x414d4154;
pub(crate) struct Store {
    db: Connection,
    id: String,
    revision: i64,
    saved: usize,
    pub phase: String,
}

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

impl Store {
    pub fn open(
        path: &Path,
        id: &str,
        create: bool,
        limit: usize,
    ) -> Result<(Self, Agent), String> {
        if id.trim().is_empty() || path.as_os_str().is_empty() || path == Path::new(":memory:") {
            return Err("expected database file and nonempty session ID".into());
        }
        let mut db = connect(path, create)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        if create {
            // Only starting a conversation may recover an automatic archive.
            // Failed history validation rolls this change back.
            tx.execute(
                "UPDATE sessions SET archived=0,revision=revision+1,
                updated_at=CAST(strftime('%s','now') AS INTEGER) WHERE id=?1 AND archived=2",
                [id],
            )
            .map_err(err)?;
            tx.execute(
                "INSERT OR IGNORE INTO sessions(id,revision,phase,row_count,todos) VALUES(?1,0,'new',0,?2)",
                params![id, r#"{"revision":0,"todos":[]}"#],
            )
            .map_err(err)?;
        }
        let (revision, phase, saved, snapshot): (i64, String, usize, String) = tx
            .query_row(
                "SELECT revision,phase,row_count,todos FROM sessions WHERE id=?1 AND archived=0",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?
            .ok_or("session not found or archived")?;
        let history = read_resume(&tx, id, saved, limit)?;
        let todos = TodoStore::restore(
            &serde_json::from_str(&snapshot).map_err(|_| "invalid task snapshot")?,
        )?;
        tx.commit().map_err(err)?;
        Ok((
            Self {
                db,
                id: id.into(),
                revision,
                saved,
                phase,
            },
            Agent {
                history,
                todos,
                ..Agent::default()
            },
        ))
    }

    /// Commit the dispatch claim after approval but before entering the handler.
    /// This is evidence of intent, never evidence that a side effect completed.
    pub(crate) fn record_dispatch(
        &mut self,
        seq: usize,
        slot: usize,
        call: &serde_json::Value,
    ) -> Result<(), String> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let body:String=tx.query_row("SELECT m.body FROM messages m JOIN sessions s ON s.id=m.session_id
        WHERE s.id=?1 AND s.archived=0 AND s.phase='calling' AND s.revision=?2 AND m.seq=?3 AND s.row_count=?4",
        params![self.id,self.revision,seq,seq+1+slot],|r|r.get(0)).map_err(err)?;
        let msg: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        if msg["role"] != "assistant" || msg["tool_calls"].get(slot) != Some(call) {
            return Err("tool request no longer matches transcript".into());
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS tool_dispatch_attempts(
          session_id TEXT NOT NULL,seq INTEGER NOT NULL,slot INTEGER NOT NULL,call_id TEXT NOT NULL,
          PRIMARY KEY(session_id,seq,slot),UNIQUE(session_id,seq,call_id),
          FOREIGN KEY(session_id,seq) REFERENCES messages(session_id,seq) ON DELETE CASCADE);",
        )
        .map_err(err)?;
        tx.execute(
            "INSERT INTO tool_dispatch_attempts(session_id,seq,slot,call_id) VALUES(?1,?2,?3,?4)",
            params![
                self.id,
                seq,
                slot,
                crate::session_rules::turns::coalesce_tool_call_id(call)
            ],
        )
        .map_err(err)?;
        tx.commit().map_err(err)
    }

    /// Compare-and-swap protects against concurrent resume and stale writers.
    pub fn flush(&mut self, agent: &Agent, phase: &str) -> Result<(), String> {
        crate::persistence::core::io_guard::check_storage_io("flush session")?;
        let rows = agent.history.get(self.saved..).ok_or("history shortened")?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let changed=tx.execute("UPDATE sessions SET revision=revision+1,updated_at=CAST(strftime('%s','now') AS INTEGER),phase=?1,row_count=?2,todos=?3 WHERE id=?4 AND revision=?5",
            params![phase,agent.history.len(),agent.todos.snapshot().to_string(),self.id,self.revision]).map_err(err)?;
        if changed != 1 {
            return Err("session changed concurrently".into());
        }
        append_batch(&tx, &self.id, self.saved, rows)?;
        tx.commit().map_err(err)?;
        self.saved = agent.history.len();
        self.revision += 1;
        self.phase = phase.into();
        Ok(())
    }
}

pub(crate) fn connect(path: &Path, create: bool) -> Result<Connection, String> {
    crate::persistence::core::io_guard::check_storage_io("open database")?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create {
        use std::fs::OpenOptions;
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(path) {
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    let path = crate::amateras_constants::resolve_parent(path)?;
    let mut db = Connection::open_with_flags(path, flags).map_err(err)?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")
        .map_err(err)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let app: i64 = tx
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .map_err(err)?;
    let version: i64 = tx
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(err)?;
    if app == 0
        && version == 0
        && create
        && tx
            .query_row("SELECT count(*) FROM sqlite_master", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(err)?
            == 0
    {
        tx.pragma_update(None, "application_id", APP_ID)
            .map_err(err)?;
        tx.execute_batch("PRAGMA user_version=1;
                CREATE TABLE sessions(id TEXT PRIMARY KEY, revision INTEGER NOT NULL, phase TEXT NOT NULL,
                   row_count INTEGER NOT NULL, todos TEXT NOT NULL);
                CREATE TABLE messages(session_id TEXT NOT NULL REFERENCES sessions(id), seq INTEGER NOT NULL,
                   body TEXT NOT NULL, PRIMARY KEY(session_id,seq));").map_err(err)?;
    } else if app != APP_ID || !(1..=3).contains(&version) {
        return Err("unsupported Amateras session database".into());
    }

    if version < 2 {
        tx.execute_batch(
            "ALTER TABLE sessions ADD COLUMN updated_at INTEGER;
                ALTER TABLE sessions ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
                PRAGMA user_version=2;",
        )
        .map_err(err)?;
    }
    if version < 3 {
        tx.execute_batch(
            "ALTER TABLE sessions ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
            CREATE TABLE state_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            PRAGMA user_version=3;",
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(db)
}

pub fn set_pinned(path: &Path, id: &str, pinned: bool) -> Result<(), String> {
    let db = connect(path, false)?;
    // Pinning is independent of turn state. A writer never overwrites this field.
    let changed = db
        .execute(
            "UPDATE sessions SET pinned=?2 WHERE id=?1 AND archived=0",
            params![id, pinned],
        )
        .map_err(err)?;
    if changed != 1 {
        return Err("session not found or archived".into());
    }
    Ok(())
}
