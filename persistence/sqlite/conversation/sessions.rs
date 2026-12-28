use super::messages::{append_batch, read_resume};
use crate::{todo::TodoStore, Agent};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

const APP_ID: i64 = 0x414d4154;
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
    pub fn open(path: &Path, id: &str, create: bool) -> Result<(Self, Agent), String> {
        if id.trim().is_empty() || path.as_os_str().is_empty() || path == Path::new(":memory:") {
            return Err("expected database file and nonempty session ID".into());
        }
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
        let mut db = Connection::open_with_flags(path, flags).map_err(err)?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;",
        )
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
        } else if app != APP_ID || version != 1 {
            return Err("not an Amateras v1 session database".into());
        }
        if create {
            tx.execute(
                "INSERT OR IGNORE INTO sessions VALUES(?1,0,'new',0,?2)",
                params![id, r#"{"revision":0,"todos":[]}"#],
            )
            .map_err(err)?;
        }
        let (revision, phase, saved, snapshot): (i64, String, usize, String) = tx
            .query_row(
                "SELECT revision,phase,row_count,todos FROM sessions WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?
            .ok_or("session not found")?;
        let history = read_resume(&tx, id, saved)?;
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
            Agent { history, todos },
        ))
    }

    /// Compare-and-swap protects against concurrent resume and stale writers.
    pub fn flush(&mut self, agent: &Agent, phase: &str) -> Result<(), String> {
        let rows = agent.history.get(self.saved..).ok_or("history shortened")?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let changed=tx.execute("UPDATE sessions SET revision=revision+1,phase=?1,row_count=?2,todos=?3 WHERE id=?4 AND revision=?5",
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
